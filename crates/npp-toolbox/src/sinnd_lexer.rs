//! The SiNND lexer of the editor, the language "SiNND (NppToolBox)" of Notepad++, over
//! `sinnd::highlight`.
//!
//! Scintilla calls the lexer from the start of the first changed line. It lexes line by line from
//! the state stored at that line and stops after the requested range as soon as the state after a
//! line equals the stored one, because the rest is then styled as before. Otherwise the rest of
//! the document is marked for restyling (`IDocument::ChangeLexerState`), which Scintilla does
//! when it shows it. A `sinnd` line state (open brackets, an open string, the previous token) does
//! not fit Scintilla's `int` line state, so the states are interned in a table shared by all
//! lexer objects, as Notepad++ creates a new lexer each time it shows a document, and the line
//! state holds the index with [`STATE_MARK`]. Fold levels follow the bracket depth.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_int};
use std::ops::Range;

use sinnd::highlight::{Highlight, LineState, TokenClass, highlight, highlight_line};

use crate::lexer_styles::{BOLD, ITALIC, Language, LexerStyle, lexer_style};
use crate::markdown_html::{HighlightedSpan, TokenKind};

pub const LANGUAGE_NAME: &CStr = c"SiNND (NppToolBox)";
pub const EXTENSIONS: [&str; 1] = ["sinnd"];

/// The style numbers of [`STYLES`].
pub mod style {
	pub const DEFAULT: u8 = 0;
	pub const COMMENT: u8 = 1;
	pub const KEYWORD: u8 = 2;
	pub const CONSTANT: u8 = 3;
	pub const NUMBER: u8 = 4;
	pub const STRING: u8 = 5;
	pub const SYMBOL: u8 = 6;
	pub const IDENTIFIER: u8 = 7;
	pub const DEFINITION_NAME: u8 = 8;
	pub const ANNOTATION: u8 = 9;
	pub const OPERATOR: u8 = 10;
	pub const BRACKET: u8 = 11;
	pub const PUNCTUATION: u8 = 12;
	pub const INVALID: u8 = 13;
}

const MUTED_COLOR: Option<u32> = Some(0x808080);

/// The styles by number, see [`style`]. The colors are mid-tones that read on light and dark
/// themes.
pub const STYLES: [LexerStyle; 14] = [
	lexer_style(c"DEFAULT", c"default", c"Spaces and line breaks", None, 0),
	lexer_style(c"COMMENT", c"comment", c"# Comment", MUTED_COLOR, ITALIC),
	lexer_style(
		c"KEYWORD",
		c"keyword",
		c"layer, model, op, import, for, if, ...",
		Some(0x3A7BD5),
		BOLD,
	),
	lexer_style(c"CONSTANT", c"literal constant", c"true, false, nothing", Some(0xC0702A), 0),
	lexer_style(c"NUMBER", c"literal numeric", c"Integer and float literals", Some(0xC0702A), 0),
	lexer_style(
		c"STRING",
		c"literal string",
		c"\"String\" and \"\"\"doc strings\"\"\"",
		Some(0x3A9A3A),
		0,
	),
	lexer_style(c"SYMBOL", c"literal symbol", c":symbol", Some(0xB05090), 0),
	lexer_style(c"IDENTIFIER", c"identifier", c"Names", None, 0),
	lexer_style(
		c"DEFINITION NAME",
		c"identifier function",
		c"The name after op, layer or model",
		Some(0xA05DC8),
		BOLD,
	),
	lexer_style(c"ANNOTATION", c"annotation", c"@annotation", Some(0xB07000), 0),
	lexer_style(c"OPERATOR", c"operator", c"+ - * / == && ...", Some(0xD0503C), 0),
	lexer_style(c"BRACKET", c"operator bracket", c"( ) [ ] { }", MUTED_COLOR, 0),
	lexer_style(c"PUNCTUATION", c"operator punctuation", c", ; : . ... -> = |", MUTED_COLOR, 0),
	lexer_style(
		c"INVALID",
		c"error",
		c"Text the lexer rejects",
		Some(0xE03030),
		crate::lexer_styles::UNDERLINE,
	),
];

/// The language for the styles file.
pub fn language() -> Language<'static> {
	Language {
		name: LANGUAGE_NAME,
		extensions: &EXTENSIONS,
		comment_attributes: "commentLine=\"#\"",
		styles: &STYLES,
	}
}

pub fn style_of_class(class: TokenClass) -> u8 {
	match class {
		TokenClass::Comment => style::COMMENT,
		TokenClass::Keyword => style::KEYWORD,
		TokenClass::Constant => style::CONSTANT,
		TokenClass::Number => style::NUMBER,
		TokenClass::String => style::STRING,
		TokenClass::Symbol => style::SYMBOL,
		TokenClass::Identifier => style::IDENTIFIER,
		TokenClass::DefinitionName => style::DEFINITION_NAME,
		TokenClass::Annotation => style::ANNOTATION,
		TokenClass::Operator => style::OPERATOR,
		TokenClass::Bracket => style::BRACKET,
		TokenClass::Punctuation => style::PUNCTUATION,
		TokenClass::Invalid => style::INVALID,
	}
}

/// The style of every byte of `text`, lexed as a whole, for code blocks.
pub fn styles_of(text: &str) -> Vec<u8> {
	let mut styles = Vec::new();
	push_styles(&mut styles, text.len(), &highlight(text));
	styles
}

/// GitHub's token kind of a class; `None` for plain text.
pub fn token_kind_of_class(class: TokenClass) -> Option<TokenKind> {
	match class {
		TokenClass::Comment => Some(TokenKind::Comment),
		TokenClass::Keyword | TokenClass::Operator => Some(TokenKind::Keyword),
		TokenClass::Constant | TokenClass::Number => Some(TokenKind::Number),
		TokenClass::String | TokenClass::Symbol => Some(TokenKind::String),
		TokenClass::DefinitionName => Some(TokenKind::Function),
		TokenClass::Annotation => Some(TokenKind::Attribute),
		TokenClass::Identifier
		| TokenClass::Bracket
		| TokenClass::Punctuation
		| TokenClass::Invalid => None,
	}
}

/// The colored tokens of a ```` ```sinnd ```` block for the HTML and RTF writers.
pub fn highlighted_spans(code: &str) -> Vec<HighlightedSpan> {
	highlight(code)
		.into_iter()
		.filter_map(|highlight| {
			let kind = token_kind_of_class(highlight.class)?;
			Some(HighlightedSpan { range: highlight.start..highlight.end, kind })
		})
		.collect()
}

/// Marks a line state as an index of the state table, so that line states left by another lexer
/// (Markdown uses bit 0) are not taken for one.
const STATE_MARK: c_int = 1 << 30;

#[derive(Default)]
struct StateTable {
	states: Vec<LineState>,
	indices: HashMap<LineState, usize>,
}

thread_local! {
	static STATES: RefCell<StateTable> = RefCell::new(StateTable::default());
}

/// The line state for `state`; 0 (unknown) if the table is full, which makes the lexer start
/// further up.
fn intern(state: &LineState) -> c_int {
	STATES.with_borrow_mut(|table| {
		let index = match table.indices.get(state) {
			Some(&index) => index,
			None if table.states.len() < (STATE_MARK - 1) as usize => {
				table.states.push(state.clone());
				table.indices.insert(state.clone(), table.states.len() - 1);
				table.states.len() - 1
			}
			None => return 0,
		};
		STATE_MARK | index as c_int
	})
}

fn state_of(line_state: c_int) -> Option<LineState> {
	if line_state & STATE_MARK == 0 || line_state < 0 {
		return None;
	}
	let index = (line_state & !STATE_MARK) as usize;
	STATES.with_borrow(|table| table.states.get(index).cloned())
}

/// Scintilla's `SC_FOLDLEVELBASE`, `SC_FOLDLEVELHEADERFLAG` and `SC_FOLDLEVELNUMBERMASK`.
pub const FOLD_LEVEL_BASE: c_int = 0x400;
pub const FOLD_LEVEL_HEADER: c_int = 0x2000;
const FOLD_LEVEL_NUMBER_MASK: c_int = 0xFFF;

/// The document as the lexer sees it, in bytes of the document encoding. Lines end after their
/// line break; `line_start(line_count())` is the length.
pub trait SinndDocument {
	fn line_count(&self) -> usize;
	fn line_start(&self, line: usize) -> usize;
	fn line_of(&self, position: usize) -> usize;
	fn read(&self, range: Range<usize>, buffer: &mut Vec<u8>);
	fn line_state(&self, line: usize) -> c_int;
	fn set_line_state(&mut self, line: usize, state: c_int);
	fn set_fold_level(&mut self, line: usize, level: c_int);
	fn is_utf8(&self) -> bool;
}

/// The styles of the lexed lines.
pub struct LexedLines {
	pub start: usize,
	pub styles: Vec<u8>,
	/// The rest of the document from here on needs styling again.
	pub restyle_from: Option<usize>,
}

/// Styles the lines from the line of `range.start` on, at least to `range.end`.
pub fn lex(document: &mut dyn SinndDocument, range: Range<usize>) -> LexedLines {
	let line_count = document.line_count();
	let mut line = document.line_of(range.start).min(line_count);
	let mut state = loop {
		if line == 0 {
			break LineState::new();
		}
		if let Some(state) = state_of(document.line_state(line)) {
			break state;
		}
		line -= 1;
	};
	let start = document.line_start(line);
	let is_utf8 = document.is_utf8();
	let mut lexed = LexedLines { start, styles: Vec::new(), restyle_from: None };
	let (mut buffer, mut highlights) = (Vec::new(), Vec::new());
	if line < line_count {
		document.set_line_state(line, intern(&state));
	}
	while line < line_count {
		let line_start = document.line_start(line);
		let line_end = document.line_start(line + 1).max(line_start);
		buffer.clear();
		document.read(line_start..line_end, &mut buffer);
		highlights.clear();
		let next = highlight_line(&line_text(&buffer, is_utf8), &state, &mut highlights);
		push_styles(&mut lexed.styles, buffer.len(), &highlights);
		document.set_fold_level(line, fold_level(&state, &next));
		line += 1;
		if line >= line_count {
			break;
		}
		let next_line_state = intern(&next);
		if line_end >= range.end {
			if document.line_state(line) != next_line_state {
				document.set_line_state(line, next_line_state);
				lexed.restyle_from = Some(line_end);
			}
			break;
		}
		document.set_line_state(line, next_line_state);
		state = next;
	}
	lexed
}

/// `bytes` as text of the same length: a line that is no valid UTF-8 (in an ANSI document) gets
/// an `x` for each byte above ASCII, which keeps the byte offsets.
pub fn line_text(bytes: &[u8], is_utf8: bool) -> Cow<'_, str> {
	if is_utf8 && let Ok(text) = std::str::from_utf8(bytes) {
		return Cow::Borrowed(text);
	}
	Cow::Owned(
		bytes.iter().map(|&byte| if byte.is_ascii() { char::from(byte) } else { 'x' }).collect(),
	)
}

fn push_styles(styles: &mut Vec<u8>, length: usize, highlights: &[Highlight]) {
	let base = styles.len();
	styles.resize(base + length, style::DEFAULT);
	for highlight in highlights {
		let end = highlight.end.min(length);
		if highlight.start < end {
			styles[base + highlight.start..base + end].fill(style_of_class(highlight.class));
		}
	}
}

/// The bracket depth at the start of the line; a header if the line opens a bracket it does not
/// close.
fn fold_level(state: &LineState, next: &LineState) -> c_int {
	let depth = state.bracket_depth().min(FOLD_LEVEL_NUMBER_MASK as usize - 0x400) as c_int;
	let header = if next.bracket_depth() > state.bracket_depth() { FOLD_LEVEL_HEADER } else { 0 };
	(FOLD_LEVEL_BASE + depth) | header
}

#[cfg(test)]
mod tests;
