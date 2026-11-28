//! Compiles the Windows resources into the exe: icon, manifest, version info and the
//! built-in wallpaper (video, end image, name).
//!
//! Keeping the built-in wallpaper *inside* the exe's resources (instead of appending it to the
//! file) keeps the exe a normal PE file, so code signing works. The resources are only mapped
//! from disk when they are read, so they don't cost memory.
//!
//! Override the built-in wallpaper with environment variables:
//!   LOOPPAPER_VIDEO, LOOPPAPER_IMAGE, LOOPPAPER_NAME

use std::path::PathBuf;

fn rc_path(p: &PathBuf) -> String {
    // .rc strings need escaped backslashes
    p.display().to_string().replace('\\', "\\\\")
}

fn rc_string(s: &str) -> String {
    s.replace('"', "\"\"")
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    for var in ["LOOPPAPER_VIDEO", "LOOPPAPER_IMAGE", "LOOPPAPER_NAME"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let video = std::env::var("LOOPPAPER_VIDEO")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("assets/builtin/video.mp4"));
    let image = std::env::var("LOOPPAPER_IMAGE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("assets/builtin/image.png"));
    let name = std::env::var("LOOPPAPER_NAME").unwrap_or_else(|_| "Aurora (built-in)".into());
    let video = std::fs::canonicalize(&video).unwrap_or_else(|_| panic!("built-in video not found: {}", video.display()));
    let image = std::fs::canonicalize(&image).unwrap_or_else(|_| panic!("built-in image not found: {}", image.display()));
    let name_file = out.join("builtin_name.txt");
    std::fs::write(&name_file, name.as_bytes()).unwrap();

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts: Vec<u32> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let commas = parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");

    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
101 RCDATA "{video}"
102 RCDATA "{image}"
103 RCDATA "{name}"

1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "LoopPaper"
      VALUE "FileDescription", "LoopPaper video wallpaper"
      VALUE "ProductName", "LoopPaper"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "LoopPaper.exe"
      VALUE "InternalName", "LoopPaper"
      VALUE "LegalCopyright", "MIT License"
      VALUE "Comments", "{comment}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = rc_path(&root.join("assets").join("app.ico")),
        manifest = rc_path(&root.join("app.manifest")),
        video = rc_path(&video),
        image = rc_path(&image),
        name = rc_path(&name_file),
        comment = rc_string("https://github.com/rishikeshvarma/LoopPaper"),
    );
    let rc_file = out.join("looppaper.rc");
    std::fs::write(&rc_file, rc).unwrap();
    embed_resource::compile(&rc_file, embed_resource::NONE);

    for p in [video, image, root.join("assets/app.ico"), root.join("app.manifest")] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
}
