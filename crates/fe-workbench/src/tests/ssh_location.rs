//! [`super::ssh_on`]: the ssh locations remote tests open.

use std::path::Path;

use fe_config::recent::ProjectLocation;

#[test]
fn a_windows_path_is_a_posix_ssh_path() {
    let parsed = |url| ProjectLocation::parse(url).unwrap();
    assert_eq!(
        super::ssh_on("box", Path::new(r"C:\Users\me\app")),
        parsed("ssh://box/C:/Users/me/app")
    );
    assert_eq!(
        super::ssh_on("box", Path::new("/home/me/app")),
        parsed("ssh://box/home/me/app")
    );
}
