//! Edits another person made (live pairing) carry `Origin::Peer`: their text
//! is the peer's in provenance, and the user's undo passes over it.

use fe_buffer::{Author, Buffer, Origin};

#[test]
fn a_peer_edit_is_authored_by_the_peer_and_user_undo_skips_it() {
    let peer = Origin::Peer("ada".into());
    let mut buffer = Buffer::new("one two");
    buffer.edit([(0..0, "my ")], Origin::User);
    buffer.edit([(10..10, " three")], peer.clone());
    assert_eq!(buffer.text().to_string(), "my one two three");
    assert_eq!(
        buffer.provenance().spans(),
        [(0..3, Author::User), (10..16, Author::Peer("ada".into()))]
    );

    buffer
        .undo(|origin| *origin == Origin::User)
        .unwrap()
        .expect("the user's edit to undo");
    assert_eq!(buffer.text().to_string(), "one two three");
    assert_eq!(
        buffer.provenance().spans(),
        [(7..13, Author::Peer("ada".into()))]
    );
    assert_eq!(buffer.undo(|origin| *origin == Origin::User), Ok(None));

    buffer
        .undo(|origin| *origin == peer)
        .unwrap()
        .expect("the peer's edit to undo");
    assert_eq!(buffer.text().to_string(), "one two");
}
