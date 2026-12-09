#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn suggests_plain_file_names_with_the_format_extension() {
    assert_eq!(
        file_name("my-repo architecture", ExportFormat::Svg),
        "my-repo architecture.svg"
    );
    assert_eq!(
        file_name("../../etc/passwd", ExportFormat::Png),
        "etc-passwd.png"
    );
    assert_eq!(
        file_name(r"C:\Users\x", ExportFormat::Pdf),
        "C--Users-x.pdf"
    );
    assert_eq!(file_name("...", ExportFormat::Pdf), "architecture.pdf");
    assert_eq!(file_name("", ExportFormat::Svg), "architecture.svg");
    assert!(file_name(&"x".repeat(500), ExportFormat::Svg).len() <= 84);
}

#[test]
fn adds_a_missing_extension_without_replacing_an_unasked_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let chosen = destination(root.join("diagram"), ExportFormat::Svg, &[]).unwrap();
    assert_eq!(chosen, root.join("diagram.svg"));
    let kept = destination(root.join("Diagram.SVG"), ExportFormat::Svg, &[]).unwrap();
    assert_eq!(kept, root.join("Diagram.SVG"));

    std::fs::write(root.join("diagram.svg"), "old").unwrap();
    let error = destination(root.join("diagram"), ExportFormat::Svg, &[]).unwrap_err();
    assert_eq!(error.code, ErrorCode::ActionBlocked);
    // Chosen in the dialog itself, which asked before replacing it.
    assert!(destination(root.join("diagram.svg"), ExportFormat::Svg, &[]).is_ok());
}

#[test]
fn refuses_relative_missing_and_protected_locations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    assert!(destination(PathBuf::from("diagram.svg"), ExportFormat::Svg, &[]).is_err());
    assert!(destination(root.join("missing").join("d.svg"), ExportFormat::Svg, &[]).is_err());
    std::fs::create_dir(root.join("folder.svg")).unwrap();
    assert!(destination(root.join("folder.svg"), ExportFormat::Svg, &[]).is_err());

    let git = root.join(".git");
    std::fs::create_dir_all(git.join("refs")).unwrap();
    let error = destination(
        git.join("refs").join("d.png"),
        ExportFormat::Png,
        std::slice::from_ref(&git),
    )
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::ActionBlocked);
    assert!(destination(root.join("d.png"), ExportFormat::Png, &[git]).is_ok());
}
