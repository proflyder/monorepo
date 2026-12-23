use naga::back::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{ShaderStage, proc::BoundsCheckPolicies};

const REGENERATE: &str = "BULB_WRITE_GLSL";

struct Shader {
    name: &'static str,
    source: &'static str,
    vertex_entry: &'static str,
    vertex: &'static str,
    fragment: &'static str,
}

macro_rules! shader {
    ($name:literal, $vertex_entry:literal) => {
        Shader {
            name: $name,
            source: include_str!(concat!("../../../../shaders/", $name, ".wgsl")),
            vertex_entry: $vertex_entry,
            vertex: include_str!(concat!(
                "../../../../android/src/main/assets/bulb/",
                $name,
                ".vert"
            )),
            fragment: include_str!(concat!(
                "../../../../android/src/main/assets/bulb/",
                $name,
                ".frag"
            )),
        }
    };
}

const SHADERS: [Shader; 3] = [
    shader!("tide", "vs_disc"),
    shader!("ribbon", "vs_main"),
    shader!("spill", "vs_main"),
];

fn translate(source: &str, stage: ShaderStage, entry: &str) -> String {
    let module = naga::front::wgsl::parse_str(source).unwrap();
    let info = Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(&module)
        .unwrap();
    let options = glsl::Options {
        version: glsl::Version::new_gles(300),
        writer_flags: glsl::WriterFlags::empty(),
        ..glsl::Options::default()
    };
    let pipeline = glsl::PipelineOptions {
        shader_stage: stage,
        entry_point: entry.into(),
        multiview: None,
    };
    let mut out = String::new();
    glsl::Writer::new(
        &mut out,
        &module,
        &info,
        &options,
        &pipeline,
        BoundsCheckPolicies::default(),
    )
    .unwrap()
    .write()
    .unwrap();
    out
}

#[test]
fn committed_glsl_matches_the_wgsl_sources() {
    let mut stale = Vec::new();
    for shader in SHADERS {
        for (extension, committed, stage, entry) in [
            (
                "vert",
                shader.vertex,
                ShaderStage::Vertex,
                shader.vertex_entry,
            ),
            ("frag", shader.fragment, ShaderStage::Fragment, "fs_main"),
        ] {
            let file = format!("{}.{extension}", shader.name);
            let fresh = translate(shader.source, stage, entry);
            if std::env::var_os(REGENERATE).is_some() {
                let dir = concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../android/src/main/assets/bulb/"
                );
                std::fs::write(format!("{dir}{file}"), &fresh).unwrap();
            } else if fresh != committed {
                stale.push(file);
            }
        }
    }
    assert!(
        stale.is_empty(),
        "{stale:?} differ from shaders/*.wgsl; rerun with {REGENERATE}=1 to write them"
    );
}
