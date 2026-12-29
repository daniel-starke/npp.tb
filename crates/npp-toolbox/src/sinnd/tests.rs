use sinnd::modules::MemoryLoader;
use sinnd_render::text::ApproximateMeasure;

use super::*;

const BLOCK: &str = "import std.nn

layer BasicBlock(x: [N, C, H, W]; out: int, stride: int = 1)
    -> (y: [N, out, H / stride, W / stride]) {
    h = ReLU(BatchNorm(Conv(x, out=out, kernel=3, stride=stride, pad=1)))
    h = BatchNorm(Conv(h, out=out, kernel=3, pad=1))
    skip = x
    if stride != 1 || out != C {
        skip = BatchNorm(Conv(x, out=out, kernel=1, stride=stride))
    }
    y = ReLU(h + skip)
}

layer Stage(x: [N, C, H, W]; out: int) -> (y: [N, out, H / 2, W / 2]) {
    y = BasicBlock(BasicBlock(x, out=out, stride=2), out=out)
}
";

const MODEL: &str = "
model Net(img: [N, 3, 32, 32]) -> (y: [N, 64, 16, 16]) {
    y = Stage(img, out=64)
}
";

fn render_block(code: &str, info: &str) -> Result<Charts> {
	render(code, info, &Options::default(), &mut MemoryLoader::new(), &mut ApproximateMeasure)
}

fn titles(charts: &Charts) -> Vec<&str> {
	charts.charts.iter().map(|chart| chart.chart.title.as_str()).collect()
}

#[test]
fn parses_info_options() {
	let (options, notes) = parse_info("sinnd show=A,B expand=2 direction=right theme=dark");
	assert_eq!(options.show, Some(vec!["A".to_owned(), "B".to_owned()]));
	assert_eq!(options.expand, Some(2));
	assert_eq!(options.direction, Some(Direction::LeftRight));
	assert_eq!(options.is_dark, Some(true));
	assert!(notes.is_empty());
	assert_eq!(parse_info("sinnd"), (BlockOptions::default(), Vec::new()));
}

#[test]
fn notes_invalid_info_options() {
	let (options, notes) =
		parse_info("SiNND size=3 loose expand=99 expand=x direction=up theme=blue show=,");
	assert_eq!(options.expand, Some(MAX_EXPAND));
	assert_eq!(options.direction, None);
	assert_eq!(options.show, None);
	assert_eq!(
		notes,
		[
			"unknown option `size`",
			"unknown option `loose`",
			"`expand` is at most 8",
			"`expand=x` is no number",
			"`direction=up` is neither `down` nor `right`",
			"`theme=blue` is neither `light` nor `dark`",
			"`show` names no definition",
		]
	);
}

#[test]
fn draws_layers_without_callers() {
	let charts = render_block(BLOCK, "sinnd").unwrap();
	assert_eq!(titles(&charts), ["Stage"]);
	assert!(charts.notes.is_empty());
	let svg = charts.charts[0].svg(None);
	assert!(svg.starts_with("<svg"));
	assert!(svg.contains("font-family=\"Segoe UI, sans-serif\""));
}

#[test]
fn labels_calls_with_their_spatial_dims() {
	let charts = render_block(BLOCK, "sinnd show=BasicBlock").unwrap();
	assert!(charts.charts[0].svg(None).contains("Conv2d"));
}

#[test]
fn draws_models_only() {
	let code = format!("{BLOCK}{MODEL}");
	let charts = render_block(&code, "sinnd").unwrap();
	assert_eq!(titles(&charts), ["Net"]);
}

#[test]
fn draws_the_definitions_shown() {
	let code = format!("{BLOCK}{MODEL}");
	let charts = render_block(&code, "sinnd show=BasicBlock,Net,Missing").unwrap();
	assert_eq!(titles(&charts), ["BasicBlock", "Net"]);
	assert_eq!(charts.notes, ["`Missing` is not defined"]);
	// definitions of `std.core` and repeated names
	let charts = render_block(&code, "sinnd show=ReLU,Stage,Stage").unwrap();
	assert_eq!(titles(&charts), ["ReLU", "Stage"]);
	assert!(charts.notes.is_empty());
	let error = render_block(&code, "sinnd show=Missing").unwrap_err();
	assert_eq!(
		error.message,
		"The block defines no model or layer to draw; `Missing` is not defined"
	);
}

#[test]
fn reports_the_first_error_with_its_line() {
	let error = render_block("import std.nn\n\nlayer L(x: [N]) -> (y: [N]) {\n    y = $\n}\n", "")
		.unwrap_err();
	assert_eq!(error.line, Some(4));
	let error = render_block("", "").unwrap_err();
	assert_eq!(error.message, "The block defines no model or layer to draw");
}

#[test]
fn reports_errors_of_imported_files() {
	let mut loader = MemoryLoader::new();
	loader.insert("blocks.sinnd", "layer L(x: [N]) -> (y: [N]) {\n    y = $\n}\n");
	let code = "import \"blocks.sinnd\"\nlayer M(x: [N]) -> (y: [N]) {\n    y = L(x)\n}\n";
	let error =
		render(code, "", &Options::default(), &mut loader, &mut ApproximateMeasure).unwrap_err();
	assert_eq!(error.line, None);
	assert!(error.message.starts_with("blocks.sinnd:2:"), "{}", error.message);
}

#[test]
fn imports_files() {
	let mut loader = MemoryLoader::new();
	loader.insert("sub/blocks.sinnd", "layer L(x: [N]) -> (y: [N]) {\n    y = x\n}\n");
	let code = "import \"sub/blocks.sinnd\"\nlayer M(x: [N]) -> (y: [N]) {\n    y = L(x)\n}\n";
	let charts = render(code, "", &Options::default(), &mut loader, &mut ApproximateMeasure);
	assert_eq!(titles(&charts.unwrap()), ["M"]);
}

#[test]
fn refuses_large_blocks() {
	let options = Options { max_text_size: 10, ..Options::default() };
	let result = render(BLOCK, "", &options, &mut MemoryLoader::new(), &mut ApproximateMeasure);
	assert!(result.is_err());
}

#[test]
fn loads_files_relative_to_the_directory() {
	let directory = std::env::temp_dir().join(format!("npp-toolbox-sinnd-{}", std::process::id()));
	std::fs::create_dir_all(directory.join("sub")).unwrap();
	std::fs::write(directory.join("sub").join("a.sinnd"), "layer A() -> () {}\n").unwrap();
	let mut loader = FileLoader { directory: Some(directory.clone()), files: Vec::new() };
	assert_eq!(loader.load("sub/a.sinnd").unwrap(), b"layer A() -> () {}\n");
	assert_eq!(loader.load("sub/missing.sinnd"), Err(LoadError::NotFound));
	assert_eq!(loader.load("sub"), Err(LoadError::NotFound));
	assert_eq!(loader.files.len(), 2);
	assert!(are_unchanged(&loader.files));
	let mut unsaved = FileLoader { directory: None, files: Vec::new() };
	assert_eq!(unsaved.load("sub/a.sinnd"), Err(LoadError::NotFound));
	std::fs::remove_dir_all(&directory).unwrap();
	assert!(!are_unchanged(&loader.files));
}

#[test]
fn renders_random_blocks_without_panicking() {
	let iterations: usize = std::env::var("RANDOM_RENDER_ITERATIONS")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(200);
	let pieces = [
		"import std.nn\n",
		"layer ",
		"model ",
		"op ",
		"L",
		"M",
		"(",
		")",
		"x",
		": [N, C]",
		"; ",
		"out: int",
		" -> ",
		"{",
		"}",
		"\n",
		"y = ",
		"ReLU(x)",
		"Linear(x, out=4)",
		"Conv(x; out, kernel=3, pad=:same)",
		"Rearrange(x, [N, (H, W)], [N, H, W])",
		"L(x)",
		"M(x)",
		"for i in 0..3 ",
		"if out > 1 ",
		"\"",
		"#",
		"@collapsed ",
		",",
		"=",
		"$",
		"é",
	];
	let infos = ["sinnd", "sinnd show=L,M expand=8", "sinnd direction=right theme=dark x"];
	let mut seed = 0x2545_f491_4f6c_dd1du64;
	let mut next = || {
		seed ^= seed << 13;
		seed ^= seed >> 7;
		seed ^= seed << 17;
		seed
	};
	for _ in 0..iterations {
		let length = (next() % 40) as usize;
		let code: String = (0..length).map(|_| pieces[next() as usize % pieces.len()]).collect();
		let info = infos[next() as usize % infos.len()];
		if let Ok(charts) = render_block(&code, info) {
			for chart in &charts.charts {
				let _ = chart.svg(None);
			}
		}
		let _ = parse_info(&code);
	}
}
