use super::*;

#[test]
fn quotes_the_executable_for_gits_shell() {
    #[cfg(windows)]
    {
        assert_eq!(
            helper_setting(Path::new(r"C:\Program Files\Myostrata\myostrata.exe")).unwrap(),
            "credential.helper=!'C:/Program Files/Myostrata/myostrata.exe' git-credential"
        );
        assert_eq!(
            helper_setting(Path::new(r"\\?\C:\Apps\it's\myostrata.exe")).unwrap(),
            r"credential.helper=!'C:/Apps/it'\''s/myostrata.exe' git-credential"
        );
    }
    #[cfg(unix)]
    {
        assert_eq!(
            helper_setting(Path::new("/opt/My Apps/it's/myostrata")).unwrap(),
            r"credential.helper=!'/opt/My Apps/it'\''s/myostrata' git-credential"
        );
        assert_eq!(helper_setting(Path::new("/opt/a\nb")), None);
    }
}

#[test]
fn does_nothing_for_other_actions() {
    let mut output = Vec::new();
    run(
        OsStr::new("unused"),
        "key",
        "capability",
        &mut "".as_bytes(),
        &mut output,
    )
    .unwrap();
    assert!(output.is_empty());
}
