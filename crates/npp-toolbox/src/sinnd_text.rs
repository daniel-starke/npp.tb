//! Text measurement and outlines for SiNND charts with DirectWrite, in `Segoe UI`.

use npp::direct_write::{self, TextEngine};
use sinnd_render::text::{ApproximateMeasure, TextStyle, VerticalMetrics, Weight};
use sinnd_render::{TextMeasure, TextOutline};

use crate::sinnd::{FONT_FAMILY, TextSystem};

/// DirectWrite for the charts; a newtype, as both the engine and the traits are foreign.
struct DirectWriteText(TextEngine);

fn engine_font(style: TextStyle) -> direct_write::Font<'static> {
	direct_write::Font {
		family: FONT_FAMILY,
		size: style.size as f32,
		weight: match style.weight {
			Weight::Regular => 400,
			Weight::Bold => 700,
		},
		is_italic: false,
	}
}

impl TextMeasure for DirectWriteText {
	fn width(&mut self, text: &str, style: TextStyle) -> f64 {
		f64::from(self.0.measure(text, engine_font(style)).0)
	}

	fn vertical_metrics(&mut self, style: TextStyle) -> VerticalMetrics {
		let font = engine_font(style);
		let Some((ascent, descent)) = self.0.vertical_metrics(font) else {
			return ApproximateMeasure.vertical_metrics(style);
		};
		let line_gap = self.0.x_height_and_line_gap(font).map_or(0.0, |(_, line_gap)| line_gap);
		VerticalMetrics {
			ascent: f64::from(ascent),
			descent: f64::from(descent),
			line_height: f64::from(ascent + descent + line_gap),
		}
	}
}

impl TextOutline for DirectWriteText {
	fn outline(&mut self, text: &str, style: TextStyle) -> Option<String> {
		self.0.outline(text, engine_font(style)).map(|outline| outline.path)
	}
}

/// Rough metrics where DirectWrite is missing, which does not happen on supported Windows.
struct EstimatedText;

impl TextMeasure for EstimatedText {
	fn width(&mut self, text: &str, style: TextStyle) -> f64 {
		ApproximateMeasure.width(text, style)
	}

	fn vertical_metrics(&mut self, style: TextStyle) -> VerticalMetrics {
		ApproximateMeasure.vertical_metrics(style)
	}
}

impl TextOutline for EstimatedText {
	fn outline(&mut self, _: &str, _: TextStyle) -> Option<String> {
		None
	}
}

/// The text system for [`crate::sinnd::GraphRenderer`].
pub fn text_system() -> Box<dyn TextSystem> {
	match TextEngine::new() {
		Some(engine) => Box::new(DirectWriteText(engine)),
		None => Box::new(EstimatedText),
	}
}
