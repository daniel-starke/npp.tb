//! SiNND code blocks as charts, with the `sinnd` and `sinnd-render` libraries.
//!
//! A block shows its root definitions, each as its own chart: every `model` of the block
//! (elaborated), else every `layer` or `op` with a body that no other definition of the block
//! calls (definition view). The info string can choose them and the layout, e.g.
//! ```` ```sinnd show=GPT,Attention expand=2 direction=right theme=dark ````. Problems with the
//! options are notes below the charts, never a failed render.
//!
//! Imports resolve relative to the directory of the Markdown file: the block itself has a root
//! path without a directory, so the library hands the loader relative paths.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

use sinnd::ast::DefinitionKind;
use sinnd::diag::{Diagnostic, Diagnostics, Severity};
use sinnd::elaborate::elaborate;
use sinnd::modules::{DefinitionId, LoadError, Lookup, Program, SourceLoader, load_program};
use sinnd::semantics::{Semantics, check_program};
use sinnd::shapes::check_shapes;
use sinnd::source::SourceMap;
use sinnd::view::definition_view;
use sinnd_render::chart::definition::definition_chart;
use sinnd_render::chart::elaborated::elaborated_chart;
use sinnd_render::chart::{Chart, ChartOptions};
use sinnd_render::{Direction, Layout, LayoutOptions, SvgOptions, TextMeasure, TextOutline, Theme};

use crate::diagram::RenderedDiagram;
use crate::mermaid::{Diagram, Error, Image, Output, PngImage, Result};

/// The deepest `expand` of the options and the settings.
pub const MAX_EXPAND: usize = 8;
/// More charts in one block are left out.
const MAX_CHARTS: usize = 16;
/// Charts with more items and edges are not laid out, against blocking Notepad++.
const MAX_CHART_ELEMENTS: usize = 5000;
/// Larger imported files are not read.
const MAX_IMPORTED_FILE_SIZE: u64 = 4 * 1024 * 1024;
/// The name of the block in messages and the root of its imports.
const ROOT_NAME: &str = "code block";
/// Text is measured with this font, which every Windows has.
pub const FONT_FAMILY: &str = "Segoe UI";
const CSS_FONT_FAMILY: &str = "Segoe UI, sans-serif";

/// The options of a block's info string.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockOptions {
	/// The definitions to draw.
	pub show: Option<Vec<String>>,
	pub expand: Option<usize>,
	pub direction: Option<Direction>,
	pub is_dark: Option<bool>,
}

/// The options of the info string after the language word, and notes on the words it ignored.
pub fn parse_info(info: &str) -> (BlockOptions, Vec<String>) {
	let mut options = BlockOptions::default();
	let mut notes = Vec::new();
	for word in info.split_whitespace().skip(1) {
		let Some((key, value)) = word.split_once('=') else {
			notes.push(format!("unknown option `{word}`"));
			continue;
		};
		match key {
			"show" => {
				let names: Vec<String> =
					value.split(',').filter(|name| !name.is_empty()).map(str::to_owned).collect();
				match names.is_empty() {
					true => notes.push("`show` names no definition".to_owned()),
					false => options.show = Some(names),
				}
			}
			"expand" => match value.parse::<usize>() {
				Ok(depth) if depth <= MAX_EXPAND => options.expand = Some(depth),
				Ok(_) => {
					notes.push(format!("`expand` is at most {MAX_EXPAND}"));
					options.expand = Some(MAX_EXPAND);
				}
				Err(_) => notes.push(format!("`expand={value}` is no number")),
			},
			"direction" => match value {
				"down" => options.direction = Some(Direction::TopBottom),
				"right" => options.direction = Some(Direction::LeftRight),
				_ => notes.push(format!("`direction={value}` is neither `down` nor `right`")),
			},
			"theme" => match value {
				"light" => options.is_dark = Some(false),
				"dark" => options.is_dark = Some(true),
				_ => notes.push(format!("`theme={value}` is neither `light` nor `dark`")),
			},
			_ => notes.push(format!("unknown option `{key}`")),
		}
	}
	(options, notes)
}

/// The defaults of the settings, which the info string overrides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
	pub is_dark: bool,
	pub direction: Direction,
	pub expand: usize,
	/// Larger blocks (in bytes) are not rendered.
	pub max_text_size: usize,
}

impl Default for Options {
	fn default() -> Self {
		Self {
			is_dark: false,
			direction: Direction::TopBottom,
			expand: ChartOptions::default().expand,
			max_text_size: 100_000,
		}
	}
}

/// A chart with its layout, ready to be written as SVG.
#[derive(Debug)]
pub struct LaidOutChart {
	chart: Chart,
	layout: Layout,
	svg_options: SvgOptions,
}

impl LaidOutChart {
	/// The SVG, with text as glyph outlines where `outline` gives them.
	pub fn svg(&self, outline: Option<&mut dyn TextOutline>) -> String {
		sinnd_render::write_svg_with(&self.chart, &self.layout, &self.svg_options, outline)
	}

	pub fn width(&self) -> f64 {
		self.layout.width
	}

	pub fn height(&self) -> f64 {
		self.layout.height
	}
}

/// The charts of a block and notes on the problems that did not prevent them.
#[derive(Debug)]
pub struct Charts {
	pub charts: Vec<LaidOutChart>,
	pub notes: Vec<String>,
}

/// Lays out the charts of the block `code` with the info string `info`.
pub fn render(
	code: &str,
	info: &str,
	options: &Options,
	loader: &mut dyn SourceLoader,
	measure: &mut dyn TextMeasure,
) -> Result<Charts> {
	if code.len() > options.max_text_size {
		return Err(Error::new(format!(
			"The graph is larger than the {} bytes of the setting MaxTextSize",
			options.max_text_size
		)));
	}
	let (block, mut notes) = parse_info(info);
	let mut map = SourceMap::new();
	let mut diagnostics = Diagnostics::new();
	let program =
		load_program(ROOT_NAME, code.as_bytes().to_vec(), loader, &mut map, &mut diagnostics);
	let semantics = check_program(&program, &mut diagnostics);
	if !diagnostics.has_errors() {
		check_shapes(&program, &semantics, &mut diagnostics);
	}
	if let Some(error) = first_error(&program, &map, &diagnostics) {
		return Err(error);
	}
	let mut roots = match &block.show {
		Some(names) => named_definitions(&program, names, &mut notes),
		None => root_definitions(&program, &semantics),
	};
	if roots.is_empty() {
		let mut message = "The block defines no model or layer to draw".to_owned();
		for note in &notes {
			let _ = write!(message, "; {note}");
		}
		return Err(Error::new(message));
	}
	if roots.len() > MAX_CHARTS {
		notes.push(format!("only the first {MAX_CHARTS} of {} charts are shown", roots.len()));
		roots.truncate(MAX_CHARTS);
	}
	let chart_options = ChartOptions { expand: block.expand.unwrap_or(options.expand) };
	let layout_options = LayoutOptions { direction: block.direction.unwrap_or(options.direction) };
	let svg_options = SvgOptions {
		theme: match block.is_dark.unwrap_or(options.is_dark) {
			true => Theme::DARK,
			false => Theme::LIGHT,
		},
		font_family: CSS_FONT_FAMILY.to_owned(),
	};
	let mut charts = Vec::new();
	for id in roots {
		let Some(definition) = program.definition(id) else { continue };
		let name = &definition.name.name;
		let chart = match definition.kind {
			DefinitionKind::Model => {
				let mut diagnostics = Diagnostics::new();
				match elaborate(&program, &semantics, id, &[], &mut diagnostics) {
					Some(graph) => elaborated_chart(&graph, &program, &chart_options),
					None => {
						return Err(first_error(&program, &map, &diagnostics).unwrap_or_else(
							|| Error::new(format!("`{name}` could not be elaborated")),
						));
					}
				}
			}
			DefinitionKind::Layer | DefinitionKind::Op => {
				match definition.body.is_some().then(|| definition_view(&program, &semantics, id)) {
					Some(Some(view)) => definition_chart(&program, &view),
					_ => {
						notes.push(format!("`{name}` has no chart"));
						continue;
					}
				}
			}
		};
		let elements = chart.items.len() + chart.edges.len();
		if elements > MAX_CHART_ELEMENTS {
			notes.push(format!(
				"`{name}` has {elements} nodes and edges, more than the {MAX_CHART_ELEMENTS} drawn"
			));
			continue;
		}
		let layout = sinnd_render::layout(&chart, &layout_options, measure);
		charts.push(LaidOutChart { chart, layout, svg_options: svg_options.clone() });
	}
	if charts.is_empty() {
		return Err(Error::new(notes.join("; ")));
	}
	Ok(Charts { charts, notes })
}

/// The first error, with the line in the block or the place in an imported file.
fn first_error(program: &Program, map: &SourceMap, diagnostics: &Diagnostics) -> Option<Error> {
	let diagnostic = diagnostics.items().iter().find(|item| item.severity == Severity::Error)?;
	let message = message_of(diagnostic);
	let file = map.file(diagnostic.span.source);
	let root_source = program.module(program.root()).map(|module| module.source);
	Some(match file {
		Some(file) if Some(diagnostic.span.source) == root_source => {
			Error::at(file.line_col(diagnostic.span.start).line, message)
		}
		Some(file) => Error::new(format!(
			"{}:{}: {message}",
			file.name(),
			file.line_col(diagnostic.span.start)
		)),
		None => Error::new(message),
	})
}

/// The message of a diagnostic with its code and help, on one line.
pub fn message_of(diagnostic: &Diagnostic) -> String {
	let mut message = format!("{} [{}]", diagnostic.message, diagnostic.code);
	if let Some(help) = &diagnostic.help {
		let _ = write!(message, "; help: {help}");
	}
	message
}

/// The definitions named in `show`, as seen from the block (its own, imported and `std.core`).
fn named_definitions(
	program: &Program,
	names: &[String],
	notes: &mut Vec<String>,
) -> Vec<DefinitionId> {
	let mut definitions = Vec::new();
	for name in names {
		match program.lookup(program.root(), name) {
			Lookup::Found(id) if !definitions.contains(&id) => definitions.push(id),
			Lookup::Found(_) => {}
			Lookup::Ambiguous(_) => notes.push(format!("`{name}` is imported several times")),
			Lookup::NotFound => notes.push(format!("`{name}` is not defined")),
		}
	}
	definitions
}

/// The models of the block, else its layers and ops with a body that no other definition of the
/// block calls.
fn root_definitions(program: &Program, semantics: &Semantics) -> Vec<DefinitionId> {
	let root = program.root();
	let own: Vec<DefinitionId> = program.definition_ids().filter(|id| id.module == root).collect();
	let kind = |id: &DefinitionId| program.definition(*id).map(|definition| definition.kind);
	let models: Vec<DefinitionId> =
		own.iter().copied().filter(|id| kind(id) == Some(DefinitionKind::Model)).collect();
	if !models.is_empty() {
		return models;
	}
	let candidates: Vec<DefinitionId> = own
		.into_iter()
		.filter(|id| program.definition(*id).is_some_and(|definition| definition.body.is_some()))
		.collect();
	let mut called = BTreeSet::new();
	for &id in &candidates {
		let Some(view) = definition_view(program, semantics, id) else { continue };
		called.extend(view.callees.values().copied().filter(|&callee| callee != id));
	}
	candidates.into_iter().filter(|id| !called.contains(id)).collect()
}

/// Reads imported files relative to a directory and records them, so that a cached chart is
/// drawn again when one of them changes.
pub struct FileLoader {
	/// `None` for unsaved documents: only the standard library resolves.
	pub directory: Option<PathBuf>,
	/// The files read, with their modification times.
	pub files: Vec<(PathBuf, Option<SystemTime>)>,
}

impl SourceLoader for FileLoader {
	fn load(&mut self, path: &str) -> std::result::Result<Vec<u8>, LoadError> {
		let directory = self.directory.as_ref().ok_or(LoadError::NotFound)?;
		let path = directory.join(path);
		let metadata = std::fs::metadata(&path).map_err(|error| load_error(&error))?;
		self.files.push((path.clone(), metadata.modified().ok()));
		if !metadata.is_file() {
			return Err(LoadError::NotFound);
		}
		if metadata.len() > MAX_IMPORTED_FILE_SIZE {
			return Err(LoadError::Failed);
		}
		std::fs::read(&path).map_err(|error| load_error(&error))
	}
}

fn load_error(error: &std::io::Error) -> LoadError {
	match error.kind() {
		std::io::ErrorKind::NotFound => LoadError::NotFound,
		std::io::ErrorKind::PermissionDenied => LoadError::PermissionDenied,
		_ => LoadError::Failed,
	}
}

/// Whether the files have the recorded modification times, missing files included.
fn are_unchanged(files: &[(PathBuf, Option<SystemTime>)]) -> bool {
	files.iter().all(|(path, modified)| {
		std::fs::metadata(path).ok().and_then(|metadata| metadata.modified().ok()) == *modified
	})
}

/// Measures text for the layouts and outlines it for PNG pictures.
pub trait TextSystem: TextMeasure + TextOutline {}

impl<T: TextMeasure + TextOutline> TextSystem for T {}

struct RenderedCharts {
	charts: Charts,
	/// The SVG of each chart, with ids unique in the page.
	svgs: Vec<Rc<Diagram>>,
}

struct CachedGraph {
	key: u64,
	options: Options,
	directory: Option<PathBuf>,
	files: Vec<(PathBuf, Option<SystemTime>)>,
	result: Result<Rc<RenderedCharts>>,
	/// The last pictures and their scale.
	pngs: Option<(f32, Vec<Rc<PngImage>>)>,
}

/// Recent blocks kept by [`GraphRenderer`].
const CACHED_GRAPHS: usize = 16;

/// Renders SiNND blocks and keeps the recent ones, so that a document is not laid out again for
/// every change of other blocks.
pub struct GraphRenderer {
	text: Box<dyn TextSystem>,
	pub options: Options,
	/// The directory of imported files, that of the Markdown document.
	pub directory: Option<PathBuf>,
	/// Most recently used last.
	cache: Vec<CachedGraph>,
}

impl GraphRenderer {
	pub fn new(text: Box<dyn TextSystem>) -> Self {
		Self { text, options: Options::default(), directory: None, cache: Vec::new() }
	}

	pub fn render(
		&mut self,
		info: &str,
		code: &str,
		is_dark: bool,
		output: Output,
	) -> Result<RenderedDiagram> {
		let options = Options { is_dark, ..self.options };
		let key = crate::mermaid::fnv1a(&[info.as_bytes(), code.as_bytes()]);
		let index = self.cache.iter().position(|cached| {
			cached.key == key
				&& cached.options == options
				&& cached.directory == self.directory
				&& are_unchanged(&cached.files)
		});
		let mut entry = match index {
			Some(index) => self.cache.remove(index),
			None => {
				self.cache.retain(|cached| cached.key != key);
				if self.cache.len() == CACHED_GRAPHS {
					let _ = self.cache.remove(0);
				}
				let mut loader =
					FileLoader { directory: self.directory.clone(), files: Vec::new() };
				let result = render(code, info, &options, &mut loader, &mut *self.text)
					.map(|charts| Rc::new(with_svgs(charts, key)));
				CachedGraph {
					key,
					options,
					directory: self.directory.clone(),
					files: loader.files,
					result,
					pngs: None,
				}
			}
		};
		let graphs = self.images(&mut entry, output);
		self.cache.push(entry);
		graphs
	}

	fn images(&mut self, entry: &mut CachedGraph, output: Output) -> Result<RenderedDiagram> {
		let rendered = entry.result.clone()?;
		let notes = rendered.charts.notes.clone();
		let Output::Png { scale } = output else {
			let images = rendered.svgs.iter().map(|svg| Image::Svg(Rc::clone(svg))).collect();
			return Ok(RenderedDiagram { images, notes });
		};
		if let Some((cached_scale, pngs)) = &entry.pngs
			&& *cached_scale == scale
		{
			let images = pngs.iter().map(|png| Image::Png(Rc::clone(png))).collect();
			return Ok(RenderedDiagram { images, notes });
		}
		let mut pngs = Vec::new();
		for chart in &rendered.charts.charts {
			// resvg is built without text, so the PNG gets the glyph outlines.
			let svg = chart.svg(Some(&mut *self.text));
			let (bytes, pixel_width, pixel_height) = npp::svg::render_png_scaled(&svg, scale)
				.ok_or_else(|| Error::new("The graph could not be drawn"))?;
			pngs.push(Rc::new(PngImage {
				bytes,
				width: chart.width().round() as u32,
				height: chart.height().round() as u32,
				pixel_width,
				pixel_height,
			}));
		}
		let images = pngs.iter().map(|png| Image::Png(Rc::clone(png))).collect();
		entry.pngs = Some((scale, pngs));
		Ok(RenderedDiagram { images, notes })
	}
}

/// Adds the SVG of each chart, its ids prefixed so that several charts in a page do not share
/// ids. The SVG refers to none of its ids.
fn with_svgs(charts: Charts, key: u64) -> RenderedCharts {
	let svgs = charts
		.charts
		.iter()
		.enumerate()
		.map(|(index, chart)| {
			let svg = chart.svg(None).replace(" id=\"", &format!(" id=\"sinnd-{key:x}-{index}-"));
			Rc::new(Diagram {
				svg,
				width: chart.width(),
				height: chart.height(),
				texts: Vec::new(),
			})
		})
		.collect();
	RenderedCharts { charts, svgs }
}

#[cfg(test)]
mod tests;
