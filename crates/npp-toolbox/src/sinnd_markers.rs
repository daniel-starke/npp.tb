//! Error markers in SiNND documents and in the ```` ```sinnd ```` blocks of Markdown documents
//! (the languages of the plugin): squiggles of two indicators that Notepad++ allocates, red for
//! errors and amber for warnings, with the message as call tip when the mouse rests on them. The
//! code is checked on a timer after the last change, and the markers are cleared on every change
//! until then. The value of an indicator run is the number of its message, starting at 1.

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use npp::ffi::{
	SciNotification, npp_notification, scintilla_change, scintilla_constant, scintilla_notification,
};
use npp::{Notepad, Scintilla};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use crate::commands::{read_setting, settings_file};
use crate::sinnd::FileLoader;
use crate::sinnd_check::{Marker, check, sinnd_blocks};
use crate::{markdown_lexer, settings, sinnd_lexer};

/// Milliseconds after the last change before the check.
const CHECK_DELAY: u32 = 400;
/// Larger documents are not checked, against blocking Notepad++.
const MAX_CHECKED_SIZE: usize = 2 * 1024 * 1024;
/// Milliseconds the mouse rests on a marker before its message shows.
const DWELL_TIME: u32 = 500;
/// `0xBBGGRR`: GitHub's red and amber.
const ERROR_COLOR: u32 = 0x2F24D1;
const WARNING_COLOR: u32 = 0x00679A;

/// The pending check timer, 0 if none.
static CHECK_TIMER: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Markers {
	/// The error and warning indicators; `None` until allocated, `Some(None)` if Notepad++ has
	/// none to give.
	indicators: Option<Option<(u32, u32)>>,
	/// The messages of the markers by editor window.
	messages: Vec<(HWND, Vec<String>)>,
}

thread_local! {
	static MARKERS: RefCell<Markers> = RefCell::new(Markers::default());
}

pub fn on_notification(notepad: &Notepad, notification: &SciNotification) {
	let header = &notification.header;
	match header.code {
		npp_notification::READY
		| npp_notification::BUFFER_ACTIVATED
		| npp_notification::LANGUAGE_CHANGED
			if header.hwnd_from == notepad.window() =>
		{
			schedule_check();
		}
		scintilla_notification::MODIFIED
			if notification.modification_type
				& (scintilla_change::INSERT_TEXT | scintilla_change::DELETE_TEXT)
				!= 0 =>
		{
			let Some(editor) = editor_of(notepad, header.hwnd_from) else { return };
			if has_markers(header.hwnd_from) {
				clear_markers(&editor);
			}
			schedule_check();
		}
		scintilla_notification::DWELL_START => {
			let Some(editor) = editor_of(notepad, header.hwnd_from) else { return };
			show_message(&editor, notification.position);
		}
		scintilla_notification::DWELL_END => {
			if let Some(editor) = editor_of(notepad, header.hwnd_from)
				&& has_markers(header.hwnd_from)
			{
				editor.cancel_call_tip();
			}
		}
		_ => {}
	}
}

fn editor_of(notepad: &Notepad, window: HWND) -> Option<Scintilla> {
	notepad.editors().into_iter().find(|editor| editor.window() == window)
}

fn has_markers(window: HWND) -> bool {
	MARKERS.with_borrow(|markers| {
		markers.messages.iter().any(|(editor, messages)| *editor == window && !messages.is_empty())
	})
}

fn schedule_check() {
	let previous = CHECK_TIMER.swap(0, Ordering::Relaxed);
	if previous != 0 {
		// SAFETY: Ends a thread timer of this thread.
		unsafe { KillTimer(core::ptr::null_mut(), previous) };
	}
	// SAFETY: A thread timer without window; Notepad++'s message loop calls the procedure.
	let timer = unsafe { SetTimer(core::ptr::null_mut(), 0, CHECK_DELAY, Some(check_now)) };
	CHECK_TIMER.store(timer, Ordering::Relaxed);
}

unsafe extern "system" fn check_now(_window: HWND, _message: u32, timer: usize, _time: u32) {
	// SAFETY: Ends the thread timer that called this procedure.
	unsafe { KillTimer(core::ptr::null_mut(), timer) };
	CHECK_TIMER.store(0, Ordering::Relaxed);
	if let Some(notepad) = npp::plugin::notepad() {
		check_current_document(&notepad);
	}
}

/// The error and warning indicators, allocated on first use.
fn indicators(notepad: &Notepad) -> Option<(u32, u32)> {
	if let Some(indicators) = MARKERS.with_borrow(|markers| markers.indicators) {
		return indicators;
	}
	let indicators = notepad.allocate_indicators(2).map(|first| (first, first + 1));
	MARKERS.with_borrow_mut(|markers| markers.indicators = Some(indicators));
	indicators
}

fn check_current_document(notepad: &Notepad) {
	let editor = notepad.current_scintilla();
	let language = editor.lexer_language();
	let is_sinnd = language == sinnd_lexer::LANGUAGE_NAME.to_str().unwrap_or_default();
	let is_markdown = language == markdown_lexer::LANGUAGE_NAME.to_str().unwrap_or_default();
	let is_enabled =
		read_setting(settings_file(notepad).as_ref(), &settings::SINND_ERROR_MARKERS) == 1;
	let is_checked = (is_sinnd || is_markdown)
		&& is_enabled
		&& usize::try_from(editor.length()).is_ok_and(|length| length <= MAX_CHECKED_SIZE);
	if !is_checked {
		if has_markers(editor.window()) {
			clear_markers(&editor);
		}
		return;
	}
	let Some((error_indicator, warning_indicator)) = indicators(notepad) else { return };
	let text = editor.whole_text();
	let directory =
		notepad.current_file_path().and_then(|path| Path::parent(&path).map(Path::to_path_buf));
	let check_code = |code: &str| {
		let mut loader = FileLoader { directory: directory.clone(), files: Vec::new() };
		check(code, &mut loader)
	};
	// Markers with ranges in `text`.
	let markers: Vec<Marker> = match is_sinnd {
		true => check_code(&text),
		false => sinnd_blocks(&text)
			.into_iter()
			.flat_map(|block| {
				check_code(&block.code).into_iter().map(move |marker| Marker {
					range: block.document_offset(marker.range.start)
						..block.document_offset(marker.range.end),
					..marker
				})
			})
			.collect(),
	};
	clear_markers(&editor);
	if markers.is_empty() {
		return;
	}
	editor.set_indicator_look(error_indicator, scintilla_constant::INDICATOR_SQUIGGLE, ERROR_COLOR);
	editor.set_indicator_look(
		warning_indicator,
		scintilla_constant::INDICATOR_SQUIGGLE,
		WARNING_COLOR,
	);
	let is_utf8 = editor.is_utf8();
	// The text is UTF-8; other encodings map by characters.
	let position = |offset: usize| match is_utf8 {
		true => offset as isize,
		false => editor.position_of_character(text[..offset].chars().count()),
	};
	let mut messages = Vec::with_capacity(markers.len());
	for marker in markers {
		let indicator = if marker.is_error { error_indicator } else { warning_indicator };
		messages.push(marker.message);
		let range = position(marker.range.start)..position(marker.range.end);
		editor.fill_indicator(indicator, range, messages.len() as i32);
	}
	if editor.mouse_dwell_time() == scintilla_constant::DWELL_NEVER {
		editor.set_mouse_dwell_time(DWELL_TIME);
	}
	let window = editor.window();
	MARKERS.with_borrow_mut(|state| {
		state.messages.retain(|(editor, _)| *editor != window);
		state.messages.push((window, messages));
	});
}

fn clear_markers(editor: &Scintilla) {
	let window = editor.window();
	let indicators = MARKERS.with_borrow_mut(|markers| {
		markers.messages.retain(|(editor, _)| *editor != window);
		markers.indicators.flatten()
	});
	if let Some((error_indicator, warning_indicator)) = indicators {
		let length = editor.length();
		editor.clear_indicator(error_indicator, 0..length);
		editor.clear_indicator(warning_indicator, 0..length);
	}
}

/// Shows the message of the marker at `position` as call tip.
fn show_message(editor: &Scintilla, position: isize) {
	if position < 0 {
		return;
	}
	let window = editor.window();
	// Copied out, as the messages to the editor must not run while the state is borrowed.
	let Some((indicators, messages)) = MARKERS.with_borrow(|markers| {
		let messages = &markers.messages.iter().find(|(editor, _)| *editor == window)?.1;
		Some((markers.indicators.flatten()?, messages.clone()))
	}) else {
		return;
	};
	let message = [indicators.0, indicators.1].into_iter().find_map(|indicator| {
		let value = editor.indicator_value_at(indicator, position);
		let index = usize::try_from(value).ok()?.checked_sub(1)?;
		messages.get(index)
	});
	if let Some(message) = message {
		editor.show_call_tip(position, message);
	}
}
