use futures::io::Cursor;

use super::*;

async fn read(bytes: Vec<u8>) -> Result<Message> {
    Message::read(Cursor::new(bytes)).await
}

fn framed(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

#[tokio::test]
async fn content_length_over_cap_is_a_protocol_error_before_allocating() {
    // The input has no body at all: an allocation would show as Eof, or abort.
    let err = read(b"Content-Length: 99999999999\r\n\r\n".to_vec()).await.unwrap_err();
    assert!(matches!(&err, Error::Protocol(m) if m.contains("99999999999")), "{err:?}");
    let just_over = format!("Content-Length: {}\r\n\r\n", Message::MAX_MESSAGE + 1);
    assert!(matches!(read(just_over.into_bytes()).await, Err(Error::Protocol(_))));
}

#[tokio::test]
async fn header_line_over_cap_is_a_protocol_error() {
    let mut bytes = format!("X-Pad: {}\r\n", "a".repeat(9 << 10)).into_bytes();
    bytes.extend(framed("{}"));
    assert!(matches!(read(bytes).await, Err(Error::Protocol(_))));
    // No line break at all within the cap.
    assert!(matches!(read(vec![b'a'; 1 << 20]).await, Err(Error::Protocol(_))));
}

#[tokio::test]
async fn one_mebibyte_message_is_read() {
    let body = format!(
        r#"{{"jsonrpc":"2.0","method":"x","params":"{}"}}"#,
        "a".repeat(1 << 20)
    );
    assert!(matches!(read(framed(&body)).await, Ok(Message::Notification(_))));
}
