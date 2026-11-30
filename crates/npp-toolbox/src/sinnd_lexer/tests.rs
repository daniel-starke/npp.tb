use super::*;

/// A document like Scintilla's: styles and line states move with the text, an inserted line
/// takes the line state of the line it splits.
struct MemoryDocument {
	text: Vec<u8>,
	styles: Vec<u8>,
	line_states: Vec<c_int>,
	fold_levels: Vec<c_int>,
	is_utf8: bool,
}

impl MemoryDocument {
	fn new(text: &str) -> Self {
		let mut document = Self {
			text: Vec::new(),
			styles: Vec::new(),
			line_states: vec![0],
			fold_levels: vec![0],
			is_utf8: true,
		};
		document.edit(0, 0, text);
		document
	}

	fn line_starts(&self) -> Vec<usize> {
		let mut starts = vec![0];
		starts.extend(
			self.text.iter().enumerate().filter(|(_, byte)| **byte == b'\n').map(|(i, _)| i + 1),
		);
		starts
	}

	/// Replaces `length` bytes at `position` with `inserted` and styles like Scintilla: from the
	/// line of the change to the end, and again where the lexer asks for it.
	fn edit(&mut self, position: usize, length: usize, inserted: &str) {
		let first_line = self.line_of(position);
		let removed_lines =
			self.text[position..position + length].iter().filter(|b| **b == b'\n').count();
		let inserted_lines = inserted.bytes().filter(|b| *b == b'\n').count();
		self.text.splice(position..position + length, inserted.bytes());
		self.styles.splice(position..position + length, std::iter::repeat_n(0, inserted.len()));
		let kept = self.line_states[first_line];
		self.line_states.drain(first_line + 1..first_line + 1 + removed_lines);
		self.fold_levels.drain(first_line + 1..first_line + 1 + removed_lines);
		for _ in 0..inserted_lines {
			self.line_states.insert(first_line + 1, kept);
			self.fold_levels.insert(first_line + 1, 0);
		}
		self.style_from(position);
	}

	fn style_from(&mut self, position: usize) {
		let mut from = Some(position);
		while let Some(position) = from {
			let end = self.text.len();
			let lexed = lex(self, position..end);
			assert!(lexed.start <= position);
			self.styles[lexed.start..lexed.start + lexed.styles.len()]
				.copy_from_slice(&lexed.styles);
			assert!(lexed.start + lexed.styles.len() >= self.text.len().min(position));
			from = lexed.restyle_from;
		}
	}
}

impl SinndDocument for MemoryDocument {
	fn line_count(&self) -> usize {
		self.line_states.len()
	}

	fn line_start(&self, line: usize) -> usize {
		self.line_starts().get(line).copied().unwrap_or(self.text.len())
	}

	fn line_of(&self, position: usize) -> usize {
		self.text[..position.min(self.text.len())].iter().filter(|b| **b == b'\n').count()
	}

	fn read(&self, range: Range<usize>, buffer: &mut Vec<u8>) {
		buffer.extend_from_slice(&self.text[range]);
	}

	fn line_state(&self, line: usize) -> c_int {
		self.line_states[line]
	}

	fn set_line_state(&mut self, line: usize, state: c_int) {
		self.line_states[line] = state;
	}

	fn set_fold_level(&mut self, line: usize, level: c_int) {
		self.fold_levels[line] = level;
	}

	fn is_utf8(&self) -> bool {
		self.is_utf8
	}
}

fn full_styles(text: &str) -> Vec<u8> {
	styles_of(text)
}

#[test]
fn highlights_code_blocks_with_github_kinds() {
	let spans = highlighted_spans("layer L() -> () {} # c");
	let kinds: Vec<(std::ops::Range<usize>, TokenKind)> =
		spans.into_iter().map(|span| (span.range, span.kind)).collect();
	assert_eq!(
		kinds,
		[(0..5, TokenKind::Keyword), (6..7, TokenKind::Function), (19..22, TokenKind::Comment)]
	);
}

#[test]
fn styles_tokens() {
	let text = "layer L(x) -> (y) { # c\n    y = @a 1 + \"s\" + f(:t)\n}\n";
	let document = MemoryDocument::new(text);
	assert_eq!(document.styles, full_styles(text));
	let at = |part: &str| document.styles[text.find(part).unwrap()];
	assert_eq!(at("layer"), style::KEYWORD);
	assert_eq!(at("L("), style::DEFINITION_NAME);
	assert_eq!(at("# c"), style::COMMENT);
	assert_eq!(at("1 +"), style::NUMBER);
	assert_eq!(at("\"s\""), style::STRING);
	assert_eq!(at(":t"), style::SYMBOL);
	assert_eq!(at("{"), style::BRACKET);
	assert_eq!(at("->"), style::PUNCTUATION);
}

#[test]
fn folds_by_brackets() {
	let document = MemoryDocument::new("layer L() -> () {\n    y = f(\n        x)\n}\n");
	assert_eq!(
		document.fold_levels,
		[
			FOLD_LEVEL_BASE | FOLD_LEVEL_HEADER,
			(FOLD_LEVEL_BASE + 1) | FOLD_LEVEL_HEADER,
			FOLD_LEVEL_BASE + 2,
			FOLD_LEVEL_BASE + 1,
			FOLD_LEVEL_BASE,
		]
	);
}

#[test]
fn restyles_the_rest_after_an_open_string() {
	let mut document = MemoryDocument::new("a = 1\nb = 2\nc = 3\n");
	document.edit(0, 0, "\"\"\"");
	let text = String::from_utf8(document.text.clone()).unwrap();
	assert_eq!(document.styles, full_styles(&text));
	assert!(document.styles.iter().skip(3).all(|&style| style == style::STRING || style == 0));
}

#[test]
fn keeps_offsets_of_ansi_text() {
	assert_eq!(line_text(b"a\xe4b", false), "axb");
	assert_eq!(line_text(b"a\xffb", true), "axb");
	assert_eq!(line_text("aäb".as_bytes(), true), "aäb");
}

#[test]
fn ignores_foreign_line_states() {
	assert_eq!(state_of(0), None);
	assert_eq!(state_of(1), None);
	assert_eq!(state_of(STATE_MARK | 0x3FFF_FFFF), None);
	let state = LineState::new();
	assert_eq!(state_of(intern(&state)), Some(state));
}

#[test]
fn styles_like_a_full_lexing() {
	let iterations: usize = std::env::var("RANDOM_LEXER_ITERATIONS")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(300);
	let pieces = [
		"\n", "\r\n", " ", "layer ", "model ", "L", "x", "(", ")", "[", "]", "{", "}", "\"",
		"\"\"\"", "\\", "#", "# c\n", "@a", ":s", "1", "1.5e", "'", "=", "->", ",", "é", "$",
		"...",
	];
	let mut seed = 0x9e37_79b9_7f4a_7c15u64;
	let mut next = || {
		seed ^= seed << 13;
		seed ^= seed >> 7;
		seed ^= seed << 17;
		seed
	};
	for _ in 0..iterations {
		let mut document = MemoryDocument::new("");
		let mut edits = Vec::new();
		for _ in 0..12 {
			let text = String::from_utf8(document.text.clone()).unwrap();
			let boundaries: Vec<usize> =
				(0..=text.len()).filter(|&index| text.is_char_boundary(index)).collect();
			let position = boundaries[next() as usize % boundaries.len()];
			let ends: Vec<usize> = boundaries
				.iter()
				.copied()
				.filter(|&end| end >= position && end <= position + 8)
				.collect();
			let end = ends[next() as usize % ends.len()];
			let inserted: String =
				(0..next() % 4).map(|_| pieces[next() as usize % pieces.len()]).collect();
			edits.push((position, end - position, inserted.clone()));
			document.edit(position, end - position, &inserted);
			let text = String::from_utf8(document.text.clone()).unwrap();
			assert_eq!(document.styles, full_styles(&text), "edits: {edits:?}");
		}
	}
}
