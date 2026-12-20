use crate::wallpaper::shader::{ENTRY, PRELUDE};
use anyhow::{Context, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

pub const MANIFEST: &str = "wallpaper.toml";
pub const MAX_PASSES: usize = 8;
pub const MAX_INPUTS: usize = 8;
pub const MAX_PARAMS: usize = 32;
pub const MAX_TEXTURES: usize = 8;
pub const MAX_TARGETS: usize = 8;
pub const MAX_IMAGE_SIDE: u32 = 4096;
pub const MAX_NOISE_SIDE: u32 = 1024;
pub const MAX_FILE_BYTES: u64 = 16 << 20;
pub const FIRST_INPUT_BINDING: u32 = 5;
const RESERVED: [&str; 12] = [
    "wallpaper",
    "Wallpaper",
    "params",
    "Params",
    "canvas",
    "canvas_uv",
    "clamp_sampler",
    "repeat_sampler",
    "band",
    "wallpaper_vs",
    ENTRY,
    "screen",
];

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Param {
    Scalar(f32),
    Vector(Vec<f32>),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Rgba16float,
    Rgba8unorm,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureSpec {
    pub name: String,
    pub image: Option<PathBuf>,
    pub noise: Option<u32>,
    #[serde(default)]
    pub seed: u32,
}

const fn full_scale() -> f32 {
    1.
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TargetSpec {
    pub name: String,
    #[serde(default = "full_scale")]
    pub scale: f32,
    #[serde(default)]
    pub feedback: bool,
    #[serde(default)]
    pub format: Format,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassSpec {
    pub shader: PathBuf,
    pub target: Option<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: Option<String>,
    pub accent: Option<[f32; 3]>,
    #[serde(default)]
    pub params: BTreeMap<String, Param>,
    #[serde(default, rename = "texture")]
    pub textures: Vec<TextureSpec>,
    #[serde(default, rename = "target")]
    pub targets: Vec<TargetSpec>,
    #[serde(default, rename = "pass")]
    pub passes: Vec<PassSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Texture(usize),
    Target(usize),
    Previous(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Pass {
    pub file: String,
    pub source: String,
    pub target: Option<usize>,
    pub inputs: Vec<Input>,
}

#[derive(Clone, Debug)]
pub struct Package {
    pub dir: PathBuf,
    pub title: String,
    pub accent: Option<[f32; 3]>,
    pub params: Vec<(String, [f32; 4])>,
    pub textures: Vec<Image>,
    pub targets: Vec<TargetSpec>,
    pub passes: Vec<Pass>,
}

fn identifier(name: &str, what: &str) -> anyhow::Result<()> {
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    ensure!(
        first_ok && chars.all(|c| c.is_ascii_alphanumeric() || c == '_') && name.len() <= 64,
        "{what} {name:?} is not a WGSL identifier"
    );
    ensure!(!name.starts_with("__"), "{what} {name:?} starts with __");
    ensure!(!RESERVED.contains(&name), "{what} {name:?} is reserved");
    Ok(())
}

pub fn inside(dir: &Path, relative: &Path) -> anyhow::Result<PathBuf> {
    ensure!(
        relative
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "{} must be a plain path inside the package",
        relative.display()
    );
    Ok(dir.join(relative))
}

fn read_bytes(path: &Path) -> anyhow::Result<Vec<u8>> {
    let size = std::fs::metadata(path)
        .with_context(|| path.display().to_string())?
        .len();
    ensure!(
        size <= MAX_FILE_BYTES,
        "{} is larger than {MAX_FILE_BYTES} bytes",
        path.display()
    );
    std::fs::read(path).with_context(|| path.display().to_string())
}

fn param_value(name: &str, param: &Param) -> anyhow::Result<([f32; 4], usize)> {
    let values: Vec<f32> = match param {
        Param::Scalar(v) => vec![*v],
        Param::Vector(v) => v.clone(),
    };
    ensure!(
        (1..=4).contains(&values.len()),
        "param {name:?} must have 1 to 4 numbers"
    );
    ensure!(
        values.iter().all(|v| v.is_finite()),
        "param {name:?} is not finite"
    );
    let mut out = [0.; 4];
    out[..values.len()].copy_from_slice(&values);
    Ok((out, values.len()))
}

const fn wgsl_type(len: usize) -> &'static str {
    match len {
        1 => "f32",
        2 => "vec2f",
        3 => "vec3f",
        _ => "vec4f",
    }
}

#[must_use]
pub fn noise(side: u32, seed: u32) -> Image {
    let mut state = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    let count = (side * side * 4) as usize;
    let mut rgba = Vec::with_capacity(count);
    for _ in 0..count {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        rgba.push((state >> 24) as u8);
    }
    Image {
        width: side,
        height: side,
        rgba,
    }
}

pub fn decode_png(bytes: &[u8]) -> anyhow::Result<Image> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = (reader.info().width, reader.info().height);
    ensure!(
        width > 0 && height > 0 && width <= MAX_IMAGE_SIDE && height <= MAX_IMAGE_SIDE,
        "image is {width}x{height}, at most {MAX_IMAGE_SIDE} per side"
    );
    let size = reader.output_buffer_size().context("image is too large")?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf)?;
    let pixels = &buf[..info.buffer_size()];
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => bail!("indexed image was not expanded"),
    };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let row = &pixels[y * info.line_size..y * info.line_size + width as usize * channels];
        for px in row.chunks_exact(channels) {
            let pixel = match channels {
                1 => [px[0], px[0], px[0], 255],
                2 => [px[0], px[0], px[0], px[1]],
                3 => [px[0], px[1], px[2], 255],
                _ => [px[0], px[1], px[2], px[3]],
            };
            rgba.extend_from_slice(&pixel);
        }
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

fn header(params: &[(String, [f32; 4], usize)], inputs: &[&str]) -> String {
    let mut out = String::from(PRELUDE);
    out.push_str("\nstruct Params {\n");
    if params.is_empty() {
        out.push_str("    @align(16) unused: f32,\n");
    }
    for (name, _, len) in params {
        let _ = writeln!(out, "    @align(16) {name}: {},", wgsl_type(*len));
    }
    out.push_str("}\n\n@group(0) @binding(1) var<uniform> params: Params;\n");
    out.push_str("@group(0) @binding(2) var<uniform> canvas: vec4f;\n");
    out.push_str("@group(0) @binding(3) var clamp_sampler: sampler;\n");
    out.push_str("@group(0) @binding(4) var repeat_sampler: sampler;\n");
    for (i, name) in inputs.iter().enumerate() {
        let _ = writeln!(
            out,
            "@group(0) @binding({}) var {name}: texture_2d<f32>;",
            FIRST_INPUT_BINDING as usize + i
        );
    }
    out.push_str("\nfn canvas_uv(pos: vec4f) -> vec2f {\n    return pos.xy * canvas.zw;\n}\n\n");
    out
}

pub fn validate_wgsl(source: &str) -> anyhow::Result<()> {
    use wgpu::naga;
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(source)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(source)))?;
    ensure!(
        module
            .entry_points
            .iter()
            .any(|e| e.name == ENTRY && e.stage == naga::ShaderStage::Fragment),
        "no @fragment fn {ENTRY}"
    );
    Ok(())
}

pub fn locate(selector: &str, packages: Option<&Path>) -> anyhow::Result<PathBuf> {
    let path = Path::new(selector);
    let dir = if path.is_absolute() || selector.contains('/') || selector.contains('\\') {
        path.to_path_buf()
    } else {
        identifier(selector, "wallpaper name")?;
        packages.context("no wallpapers directory")?.join(selector)
    };
    if dir.file_name().is_some_and(|f| f == MANIFEST) {
        return Ok(dir.parent().map(Path::to_path_buf).unwrap_or_default());
    }
    Ok(dir)
}

pub fn parse(text: &str) -> anyhow::Result<Manifest> {
    Ok(toml::from_str(text)?)
}

fn check_names(manifest: &Manifest) -> anyhow::Result<()> {
    ensure!(
        manifest.params.len() <= MAX_PARAMS,
        "at most {MAX_PARAMS} params"
    );
    ensure!(
        manifest.textures.len() <= MAX_TEXTURES,
        "at most {MAX_TEXTURES} textures"
    );
    ensure!(
        manifest.targets.len() <= MAX_TARGETS,
        "at most {MAX_TARGETS} targets"
    );
    ensure!(
        (1..=MAX_PASSES).contains(&manifest.passes.len()),
        "1 to {MAX_PASSES} passes"
    );
    for name in manifest.params.keys() {
        identifier(name, "param")?;
    }
    let mut seen: Vec<&str> = Vec::new();
    let names = manifest
        .textures
        .iter()
        .map(|t| t.name.as_str())
        .chain(manifest.targets.iter().map(|t| t.name.as_str()));
    for name in names {
        identifier(name, "texture or target")?;
        ensure!(
            !seen.contains(&name) && !manifest.params.contains_key(name),
            "name {name:?} is used twice"
        );
        seen.push(name);
    }
    for t in &manifest.targets {
        ensure!(
            t.scale.is_finite() && t.scale > 0. && t.scale <= 1.,
            "target {:?} scale must be in (0, 1]",
            t.name
        );
    }
    Ok(())
}

fn resolve_passes(manifest: &Manifest) -> anyhow::Result<Vec<(Option<usize>, Vec<Input>)>> {
    let target = |name: &str| manifest.targets.iter().position(|t| t.name == name);
    let texture = |name: &str| manifest.textures.iter().position(|t| t.name == name);
    let mut written = vec![false; manifest.targets.len()];
    let mut out = Vec::new();
    let last = manifest.passes.len() - 1;
    for (i, pass) in manifest.passes.iter().enumerate() {
        let writes = match pass.target.as_deref() {
            None | Some("screen") => None,
            Some(name) => {
                Some(target(name).with_context(|| format!("pass {i}: no target {name:?}"))?)
            }
        };
        ensure!(
            (i == last) == writes.is_none(),
            "pass {i}: only the last pass draws to the screen, every other pass writes a target"
        );
        ensure!(
            pass.inputs.len() <= MAX_INPUTS,
            "pass {i}: at most {MAX_INPUTS} inputs"
        );
        let mut inputs = Vec::new();
        for name in &pass.inputs {
            let input = if let Some(t) = target(name) {
                let spec = &manifest.targets[t];
                ensure!(
                    spec.feedback || (written[t] && writes != Some(t)),
                    "pass {i}: target {name:?} is read before it is written; mark it feedback to read the previous frame"
                );
                if written[t] {
                    Input::Target(t)
                } else {
                    Input::Previous(t)
                }
            } else if let Some(t) = texture(name) {
                Input::Texture(t)
            } else {
                bail!("pass {i}: no texture or target {name:?}");
            };
            ensure!(!inputs.contains(&input), "pass {i}: input {name:?} twice");
            inputs.push(input);
        }
        if let Some(t) = writes {
            ensure!(
                !(written[t] && manifest.targets[t].feedback),
                "pass {i}: feedback target {:?} is written twice",
                manifest.targets[t].name
            );
            written[t] = true;
        }
        out.push((writes, inputs));
    }
    for (t, spec) in manifest.targets.iter().enumerate() {
        ensure!(written[t], "target {:?} is never written", spec.name);
    }
    Ok(out)
}

fn load_texture(dir: &Path, spec: &TextureSpec) -> anyhow::Result<Image> {
    match (&spec.image, spec.noise) {
        (Some(file), None) => {
            let path = inside(dir, file)?;
            decode_png(&read_bytes(&path)?).with_context(|| path.display().to_string())
        }
        (None, Some(side)) => {
            ensure!(
                (1..=MAX_NOISE_SIDE).contains(&side),
                "texture {:?}: noise side must be 1 to {MAX_NOISE_SIDE}",
                spec.name
            );
            Ok(noise(side, spec.seed))
        }
        _ => bail!(
            "texture {:?} needs exactly one of image or noise",
            spec.name
        ),
    }
}

pub fn load(dir: &Path) -> anyhow::Result<Package> {
    let manifest_path = dir.join(MANIFEST);
    let text = String::from_utf8(read_bytes(&manifest_path)?)
        .with_context(|| manifest_path.display().to_string())?;
    let manifest = parse(&text).with_context(|| manifest_path.display().to_string())?;
    check_names(&manifest)?;
    let resolved = resolve_passes(&manifest)?;
    let mut params = Vec::new();
    for (name, param) in &manifest.params {
        let (value, len) = param_value(name, param)?;
        params.push((name.clone(), value, len));
    }
    let textures = manifest
        .textures
        .iter()
        .map(|spec| load_texture(dir, spec))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut passes = Vec::new();
    for ((writes, inputs), spec) in resolved.into_iter().zip(&manifest.passes) {
        let path = inside(dir, &spec.shader)?;
        let fragment =
            String::from_utf8(read_bytes(&path)?).with_context(|| path.display().to_string())?;
        let names: Vec<&str> = spec.inputs.iter().map(String::as_str).collect();
        let source = format!("{}{fragment}", header(&params, &names));
        let file = spec.shader.display().to_string();
        validate_wgsl(&source).with_context(|| file.clone())?;
        passes.push(Pass {
            file,
            source,
            target: writes,
            inputs,
        });
    }
    if let Some(accent) = manifest.accent {
        ensure!(accent.iter().all(|c| c.is_finite()), "accent is not finite");
    }
    let title = manifest.name.clone().unwrap_or_else(|| {
        dir.file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    });
    Ok(Package {
        dir: dir.to_path_buf(),
        title,
        accent: manifest.accent.map(|a| a.map(|c| c.clamp(0., 1.))),
        params: params.into_iter().map(|(n, v, _)| (n, v)).collect(),
        textures,
        targets: manifest.targets,
        passes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> anyhow::Result<Vec<(Option<usize>, Vec<Input>)>> {
        let m = parse(text)?;
        check_names(&m)?;
        resolve_passes(&m)
    }

    #[test]
    fn feedback_targets_may_read_themselves() {
        let r = manifest(
            "[[target]]\nname = \"trail\"\nfeedback = true\n[[pass]]\nshader = \"a.wgsl\"\ntarget = \"trail\"\ninputs = [\"trail\"]\n[[pass]]\nshader = \"b.wgsl\"\ninputs = [\"trail\"]\n",
        )
        .unwrap();
        assert_eq!(r[0], (Some(0), vec![Input::Previous(0)]));
        assert_eq!(r[1], (None, vec![Input::Target(0)]));
    }

    #[test]
    fn rejects_bad_graphs() {
        let cases = [
            "",
            "[[pass]]\nshader = \"a.wgsl\"\ntarget = \"x\"\n",
            "[[target]]\nname = \"t\"\n[[pass]]\nshader = \"a.wgsl\"\ntarget = \"t\"\ninputs = [\"t\"]\n[[pass]]\nshader = \"b.wgsl\"\n",
            "[[target]]\nname = \"t\"\n[[pass]]\nshader = \"b.wgsl\"\ninputs = [\"t\"]\n",
            "[[pass]]\nshader = \"a.wgsl\"\ninputs = [\"missing\"]\n",
            "[[target]]\nname = \"canvas\"\n[[pass]]\nshader = \"a.wgsl\"\ntarget = \"canvas\"\n[[pass]]\nshader = \"b.wgsl\"\n",
            "[[target]]\nname = \"t\"\nscale = 2.0\n[[pass]]\nshader = \"a.wgsl\"\ntarget = \"t\"\n[[pass]]\nshader = \"b.wgsl\"\n",
            "[[pass]]\nshader = \"a.wgsl\"\ncolour = 1\n",
            "[[pass]]\nshader = \"a.wgsl\"\n[[pass]]\nshader = \"b.wgsl\"\n",
            "[params]\n\"bad-name\" = 1.0\n[[pass]]\nshader = \"a.wgsl\"\n",
        ];
        for text in cases {
            assert!(manifest(text).is_err(), "{text}");
        }
    }

    #[test]
    fn header_declares_params_and_inputs() {
        let params = vec![
            ("speed".to_owned(), [1., 0., 0., 0.], 1),
            ("tint".to_owned(), [0.1, 0.2, 0.3, 0.], 3),
        ];
        let source = format!(
            "{}@fragment fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {{ let c = textureSample(trail, clamp_sampler, canvas_uv(p)); return c + vec4f(params.tint * params.speed, band(3u)); }}",
            header(&params, &["trail"])
        );
        validate_wgsl(&source).unwrap();
        assert!(validate_wgsl("fn nothing() {}").is_err());
        assert!(validate_wgsl("@fragment fn fs_main( -> {").is_err());
    }

    #[test]
    fn param_values_and_paths() {
        assert_eq!(
            param_value("a", &Param::Vector(vec![1., 2.])).unwrap(),
            ([1., 2., 0., 0.], 2)
        );
        assert!(param_value("a", &Param::Vector(vec![])).is_err());
        assert!(param_value("a", &Param::Scalar(f32::NAN)).is_err());
        assert!(inside(Path::new("/p"), Path::new("../x.wgsl")).is_err());
        assert!(inside(Path::new("/p"), Path::new("/etc/x.wgsl")).is_err());
        assert_eq!(
            inside(Path::new("/p"), Path::new("shaders/x.wgsl")).unwrap(),
            Path::new("/p/shaders/x.wgsl")
        );
        let dir = Path::new("/w");
        assert_eq!(locate("echo", Some(dir)).unwrap(), Path::new("/w/echo"));
        assert_eq!(
            locate("/a/echo/wallpaper.toml", None).unwrap(),
            Path::new("/a/echo")
        );
        assert!(locate("echo", None).is_err());
        assert!(locate("..", Some(dir)).is_err());
    }

    #[test]
    fn noise_is_deterministic_and_png_round_trips() {
        let a = noise(8, 1);
        assert_eq!(a, noise(8, 1));
        assert_ne!(a.rgba, noise(8, 2).rgba);
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, 2, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 0, 255, 0]).unwrap();
        }
        let img = decode_png(&bytes).unwrap();
        assert_eq!(img.rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(decode_png(b"nope").is_err());
    }
}
