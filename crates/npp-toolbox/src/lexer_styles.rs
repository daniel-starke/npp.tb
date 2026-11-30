//! The styles file `plugins/Config/NppToolBox.xml` of the plugin's lexers. Notepad++ applies only
//! this file's styles to an external lexer, and does not load the plugin without it.

use std::ffi::CStr;

/// Notepad++'s `fontStyle` bits.
pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;

pub struct LexerStyle {
	pub name: &'static CStr,
	/// Lexilla's style tags (`SCI_TAGSOFSTYLE`).
	pub tags: &'static CStr,
	pub description: &'static CStr,
	/// The default text color (`0xRRGGBB`); `None` takes the color of the theme's default
	/// style. The colors are mid-tones that read on light and on dark themes.
	pub color: Option<u32>,
	/// Notepad++'s `fontStyle`: 1 bold, 2 italic, 4 underlined.
	pub font_style: u8,
}

pub const fn lexer_style(
	name: &'static CStr,
	tags: &'static CStr,
	description: &'static CStr,
	color: Option<u32>,
	font_style: u8,
) -> LexerStyle {
	LexerStyle { name, tags, description, color, font_style }
}

/// A language of the styles file.
pub struct Language<'a> {
	pub name: &'static CStr,
	/// The file extensions Notepad++ opens with the language, without dots.
	pub extensions: &'a [&'a str],
	/// The comment attributes of the `<Language>` element, already escaped, e.g.
	/// `commentLine="#"`.
	pub comment_attributes: &'static str,
	pub styles: &'static [LexerStyle],
}

impl Language<'_> {
	fn name(&self) -> &str {
		self.name.to_str().unwrap_or_default()
	}

	fn language_element(&self) -> String {
		format!(
			"\t\t<Language name=\"{}\" ext=\"{}\" {} />",
			self.name(),
			self.extensions.join(" "),
			self.comment_attributes
		)
	}

	fn lexer_type_lines(&self) -> Vec<String> {
		let name = self.name();
		let mut lines = vec![format!("\t\t<LexerType name=\"{name}\" desc=\"{name}\" ext=\"\">")];
		for (id, style) in self.styles.iter().enumerate() {
			// `colorStyle` 1 sets only the text color, 0 neither color: the background and
			// missing text colors come from the default style of the theme, light or dark.
			let (color, color_style) = match style.color {
				Some(color) => (color, 1),
				None => (0x000000, 0),
			};
			lines.push(format!(
				"\t\t\t<WordsStyle name=\"{}\" styleID=\"{id}\" fgColor=\"{color:06X}\" bgColor=\"FFFFFF\" colorStyle=\"{color_style}\" fontName=\"\" fontStyle=\"{}\" fontSize=\"\" />",
				style.name.to_str().unwrap_or_default(),
				style.font_style,
			));
		}
		lines.push("\t\t</LexerType>".to_owned());
		lines
	}
}

/// A new styles file with `languages`.
pub fn styles_file(languages: &[Language], line_ending: &str) -> String {
	let mut lines = vec![
		"<?xml version=\"1.0\" encoding=\"UTF-8\" ?>".to_owned(),
		"<NotepadPlus>".to_owned(),
		"\t<Languages>".to_owned(),
	];
	lines.extend(languages.iter().map(Language::language_element));
	lines.extend(["\t</Languages>".to_owned(), "\t<LexerStyles>".to_owned()]);
	lines.extend(languages.iter().flat_map(Language::lexer_type_lines));
	lines.extend(["\t</LexerStyles>".to_owned(), "</NotepadPlus>".to_owned(), String::new()]);
	lines.join(line_ending)
}

/// `file` with the languages it lacks, added before the end of its `<Languages>` and
/// `<LexerStyles>` elements; `None` if it has them all or lacks these elements. The rest of the
/// file, which the user may have changed, is kept.
pub fn add_missing_languages(file: &str, languages: &[Language]) -> Option<String> {
	let missing: Vec<&Language> = languages
		.iter()
		.filter(|language| !file.contains(&format!("<Language name=\"{}\"", language.name())))
		.collect();
	if missing.is_empty() {
		return None;
	}
	let line_ending = if file.contains("\r\n") { "\r\n" } else { "\n" };
	let languages_end = file.find("</Languages>")?;
	let styles_end = file.find("</LexerStyles>")?;
	if styles_end < languages_end {
		return None;
	}
	// Inserted at the start of the line of each end tag, so that the end tags keep their
	// indentation.
	let line_start = |position: usize| file[..position].rfind('\n').map_or(0, |index| index + 1);
	let (languages_at, styles_at) = (line_start(languages_end), line_start(styles_end));
	let insertion = |lines: Vec<String>| {
		let mut text = lines.join(line_ending);
		text.push_str(line_ending);
		text
	};
	let mut result = String::with_capacity(file.len() + 4096);
	result.push_str(&file[..languages_at]);
	result
		.push_str(&insertion(missing.iter().map(|language| language.language_element()).collect()));
	result.push_str(&file[languages_at..styles_at]);
	result.push_str(&insertion(
		missing.iter().flat_map(|language| language.lexer_type_lines()).collect(),
	));
	result.push_str(&file[styles_at..]);
	Some(result)
}

#[cfg(test)]
mod tests {
	use super::*;

	const STYLES: [LexerStyle; 2] = [
		lexer_style(c"DEFAULT", c"default", c"Text", None, 0),
		lexer_style(c"HEADING 1", c"heading", c"Heading", Some(0xA05DC8), BOLD),
	];

	const MARKDOWN: Language = Language {
		name: c"Markdown (NppToolBox)",
		extensions: &["md", "markdown"],
		comment_attributes: "commentStart=\"&lt;!--\" commentEnd=\"--&gt;\"",
		styles: &STYLES,
	};

	const OTHER: Language = Language {
		name: c"Other (NppToolBox)",
		extensions: &["other"],
		comment_attributes: "commentLine=\"#\"",
		styles: &STYLES,
	};

	#[test]
	fn writes_the_styles_file() {
		let file = styles_file(&[MARKDOWN, OTHER], "\n");
		assert!(file.contains(
			"\n\t\t<Language name=\"Markdown (NppToolBox)\" ext=\"md markdown\" commentStart=\"&lt;!--\" commentEnd=\"--&gt;\" />\n\t\t<Language name=\"Other (NppToolBox)\" ext=\"other\" commentLine=\"#\" />\n\t</Languages>\n"
		));
		assert!(file.contains(
			"<LexerType name=\"Markdown (NppToolBox)\" desc=\"Markdown (NppToolBox)\" ext=\"\">"
		));
		assert!(file.contains(
			"<WordsStyle name=\"HEADING 1\" styleID=\"1\" fgColor=\"A05DC8\" bgColor=\"FFFFFF\" colorStyle=\"1\" fontName=\"\" fontStyle=\"1\" fontSize=\"\" />"
		));
		assert!(file.contains(
			"name=\"DEFAULT\" styleID=\"0\" fgColor=\"000000\" bgColor=\"FFFFFF\" colorStyle=\"0\""
		));
		assert_eq!(file.matches("<WordsStyle ").count(), 4);
		assert!(file.ends_with("\t</LexerStyles>\n</NotepadPlus>\n"));
	}

	#[test]
	fn adds_missing_languages_and_keeps_the_rest() {
		let old = styles_file(&[MARKDOWN], "\r\n");
		let new = add_missing_languages(&old, &[MARKDOWN, OTHER]);
		assert_eq!(new, Some(styles_file(&[MARKDOWN, OTHER], "\r\n")));
		let changed = old.replacen("A05DC8", "123456", 1);
		let new = add_missing_languages(&changed, &[MARKDOWN, OTHER]).unwrap();
		assert!(new.contains("fgColor=\"123456\""));
		assert!(new.contains("<LexerType name=\"Other (NppToolBox)\""));
		assert_eq!(add_missing_languages(&new, &[MARKDOWN, OTHER]), None);
		assert_eq!(add_missing_languages("<NotepadPlus/>", &[OTHER]), None);
	}
}
