//! The error markers of SiNND code: parse, static semantics and shape checks of a `.sinnd`
//! document or of the ```` ```sinnd ```` blocks of a Markdown document, as byte ranges with
//! their messages.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use sinnd::diag::{Diagnostics, Severity};
use sinnd::modules::{SourceLoader, load_program};
use sinnd::semantics::check_program;
use sinnd::shapes::check_shapes;
use sinnd::source::SourceMap;

use crate::markdown_html::parser_options;
use crate::sinnd::message_of;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
	/// Byte range in the checked text, never empty unless the text is.
	pub range: Range<usize>,
	pub is_error: bool,
	pub message: String,
}

/// The diagnostics of `code`, whose imports `loader` reads. Problems in imported files are marked
/// on the first line, with their place in the message.
pub fn check(code: &str, loader: &mut dyn SourceLoader) -> Vec<Marker> {
	let mut map = SourceMap::new();
	let mut diagnostics = Diagnostics::new();
	let program =
		load_program("code", code.as_bytes().to_vec(), loader, &mut map, &mut diagnostics);
	let semantics = check_program(&program, &mut diagnostics);
	if !diagnostics.has_errors() {
		check_shapes(&program, &semantics, &mut diagnostics);
	}
	let root_source = program.module(program.root()).map(|module| module.source);
	let first_line_end = code.find(['\r', '\n']).unwrap_or(code.len());
	diagnostics
		.items()
		.iter()
		.map(|diagnostic| {
			let message = message_of(diagnostic);
			let is_error = diagnostic.severity == Severity::Error;
			let span = diagnostic.span;
			match map.file(span.source) {
				Some(_) if Some(span.source) == root_source => {
					Marker { range: visible_range(code, span.start..span.end), is_error, message }
				}
				Some(file) => Marker {
					range: visible_range(code, 0..first_line_end),
					is_error,
					message: format!("{}:{}: {message}", file.name(), file.line_col(span.start)),
				},
				None => Marker { range: visible_range(code, 0..first_line_end), is_error, message },
			}
		})
		.collect()
}

/// `range` within `text` on character boundaries, at least one character long: an empty range
/// covers the character after it, or before it at the end of the text.
fn visible_range(text: &str, range: Range<usize>) -> Range<usize> {
	let floor = |mut index: usize| {
		index = index.min(text.len());
		while !text.is_char_boundary(index) {
			index -= 1;
		}
		index
	};
	let (start, end) = (floor(range.start), floor(range.end.max(range.start)));
	if start < end {
		return start..end;
	}
	match text[start..].chars().next() {
		Some(next) => start..start + next.len_utf8(),
		None => match text[..start].chars().next_back() {
			Some(previous) => start - previous.len_utf8()..start,
			None => start..start,
		},
	}
}

/// A ```` ```sinnd ```` block of a Markdown document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlock {
	pub code: String,
	/// The parts of `code` and where they are in the document: offset in `code`, offset in
	/// the document. Blocks in quotes and lists have several.
	pub parts: Vec<(usize, usize)>,
}

impl CodeBlock {
	/// The document offset of an offset in the code.
	pub fn document_offset(&self, offset: usize) -> usize {
		let index = self.parts.partition_point(|&(code_offset, _)| code_offset <= offset);
		match index.checked_sub(1).and_then(|index| self.parts.get(index)) {
			Some(&(code_offset, document_offset)) => document_offset + offset - code_offset,
			None => offset,
		}
	}
}

/// The ```` ```sinnd ```` blocks of `markdown`; the code is the source text, line breaks
/// included as written.
pub fn sinnd_blocks(markdown: &str) -> Vec<CodeBlock> {
	let mut blocks = Vec::new();
	let mut current: Option<CodeBlock> = None;
	for (event, range) in Parser::new_ext(markdown, parser_options()).into_offset_iter() {
		match event {
			Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
				let language = info.split_whitespace().next().unwrap_or("");
				if language.eq_ignore_ascii_case("sinnd") {
					current = Some(CodeBlock { code: String::new(), parts: Vec::new() });
				}
			}
			Event::Text(_) => {
				if let Some(block) = &mut current
					&& let Some(text) = markdown.get(range.clone())
				{
					block.parts.push((block.code.len(), range.start));
					block.code.push_str(text);
				}
			}
			Event::End(TagEnd::CodeBlock) => blocks.extend(current.take()),
			_ => {}
		}
	}
	blocks
}

#[cfg(test)]
mod tests {
	use sinnd::modules::MemoryLoader;

	use super::*;

	#[test]
	fn marks_errors_and_warnings() {
		let code = "layer L(x: [N]) -> (y: [N]) {\n    y = $\n}\n";
		let markers = check(code, &mut MemoryLoader::new());
		assert!(!markers.is_empty());
		let first = &markers[0];
		assert!(first.is_error);
		assert_eq!(&code[first.range.clone()], "$");
		assert!(first.message.contains("[E"), "{}", first.message);
		assert!(
			check("layer L(x: [N]) -> (y: [N]) {\n    y = x\n}\n", &mut MemoryLoader::new())
				.is_empty()
		);
	}

	#[test]
	fn marks_problems_of_imported_files_on_the_first_line() {
		let mut loader = MemoryLoader::new();
		loader.insert("a.sinnd", "layer A(x: [N]) -> (y: [N]) {\n    y = $\n}\n");
		let code = "import \"a.sinnd\"\nlayer M(x: [N]) -> (y: [N]) {\n    y = A(x)\n}\n";
		let markers = check(code, &mut loader);
		assert_eq!(markers[0].range, 0..16);
		assert!(markers[0].message.starts_with("a.sinnd:2:"), "{}", markers[0].message);
	}

	#[test]
	fn widens_empty_ranges() {
		assert_eq!(visible_range("ab", 1..1), 1..2);
		assert_eq!(visible_range("ab", 2..2), 1..2);
		assert_eq!(visible_range("aé", 2..2), 1..3);
		assert_eq!(visible_range("", 0..0), 0..0);
		assert_eq!(visible_range("ab", 5..9), 1..2);
	}

	#[test]
	fn finds_sinnd_blocks() {
		let markdown = "# T\n\n```SiNND x\nlayer\n  L\n```\n\n> ```sinnd\n> a\n> b\n> ```\n\n```rust\nx\n```\n";
		let blocks = sinnd_blocks(markdown);
		assert_eq!(blocks.len(), 2);
		assert_eq!(blocks[0].code, "layer\n  L\n");
		assert_eq!(blocks[0].document_offset(0), markdown.find("layer").unwrap());
		assert_eq!(blocks[0].document_offset(8), markdown.find("L\n```").unwrap());
		assert_eq!(blocks[1].code, "a\nb\n");
		assert_eq!(blocks[1].document_offset(2), markdown.find("b\n> ```").unwrap());
	}
}
