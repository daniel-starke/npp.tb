//! The diagram blocks of the Markdown writers: ```` ```mermaid ```` diagrams and
//! ```` ```sinnd ```` graphs.

use crate::mermaid::{DiagramRenderer, Image, Output, Result};
use crate::sinnd::GraphRenderer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagramLanguage {
	Mermaid,
	Sinnd,
}

impl DiagramLanguage {
	/// The diagram language of a code block's language word, which ignores case.
	pub fn of(language: &str) -> Option<Self> {
		if language.eq_ignore_ascii_case("mermaid") {
			Some(Self::Mermaid)
		} else if language.eq_ignore_ascii_case("sinnd") {
			Some(Self::Sinnd)
		} else {
			None
		}
	}

	/// What the block shows, for the alternative text of pictures and error messages.
	pub fn subject(self) -> &'static str {
		match self {
			Self::Mermaid => "Mermaid diagram",
			Self::Sinnd => "SiNND graph",
		}
	}
}

/// The pictures of a diagram block, one per chart, and notes on the problems that did not
/// prevent them.
pub struct RenderedDiagram {
	pub images: Vec<Image>,
	pub notes: Vec<String>,
}

impl RenderedDiagram {
	pub fn single(image: Image) -> Self {
		Self { images: vec![image], notes: Vec::new() }
	}
}

/// Renders the code of a diagram block for the Markdown writers, given its language, the whole
/// info string and the code. `None` keeps the block as code.
pub type RenderDiagram<'a> =
	dyn FnMut(DiagramLanguage, &str, &str, Output) -> Option<Result<RenderedDiagram>> + 'a;

/// The renderers of both languages and whether the settings enable them.
pub struct Diagrams {
	pub mermaid: DiagramRenderer,
	pub sinnd: GraphRenderer,
	pub renders_mermaid: bool,
	pub renders_sinnd: bool,
}

impl Diagrams {
	pub fn render(
		&mut self,
		language: DiagramLanguage,
		info: &str,
		code: &str,
		is_dark: bool,
		output: Output,
	) -> Option<Result<RenderedDiagram>> {
		match language {
			DiagramLanguage::Mermaid => self
				.renders_mermaid
				.then(|| self.mermaid.render(code, is_dark, output).map(RenderedDiagram::single)),
			DiagramLanguage::Sinnd => {
				self.renders_sinnd.then(|| self.sinnd.render(info, code, is_dark, output))
			}
		}
	}
}
