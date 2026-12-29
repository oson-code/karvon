use std::io;

use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// Room for a profile with many thousand nodes, but not for filling the memory.
const LIMIT: u32 = 64 * 1024 * 1024;

/// Sends one message: its length, then the message as JSON.
///
/// # Errors
///
/// Fails if the connection is closed, or if the message is too long.
pub async fn write<T: Serialize + Sync>(
    stream: &mut (impl AsyncWrite + Unpin + Send),
    message: &T,
) -> io::Result<()> {
    let json = serde_json::to_vec(message)?;
    let length = u32::try_from(json.len())
        .ok()
        .filter(|length| *length <= LIMIT)
        .ok_or_else(too_long)?;
    stream.write_u32(length).await?;
    stream.write_all(&json).await?;
    stream.flush().await
}

/// Waits for one message.
///
/// # Errors
///
/// Fails if the connection is closed, or if this is not a message of type `T`.
pub async fn read<T: DeserializeOwned>(
    stream: &mut (impl AsyncRead + Unpin + Send),
) -> io::Result<T> {
    let length = stream.read_u32().await?;
    if length > LIMIT {
        return Err(too_long());
    }
    let mut json = Vec::new();
    // Grows with what really arrives, whatever length was announced.
    let read = stream.take(length.into()).read_to_end(&mut json).await?;
    if read < length as usize {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&json)?)
}

fn too_long() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the message is too long")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Request};

    #[tokio::test]
    async fn messages_arrive_one_by_one() {
        let run = Request::Run {
            config: "{\"rules\": []}".repeat(10_000),
            port: 7890,
        };
        let (mut client, mut helper) = tokio::io::duplex(1024);
        let send = async {
            write(&mut client, &run).await.unwrap();
            write(&mut client, &Event::Stopped).await.unwrap();
        };
        let receive = async {
            assert_eq!(read::<Request>(&mut helper).await.unwrap(), run);
            assert_eq!(read::<Event>(&mut helper).await.unwrap(), Event::Stopped);
        };
        tokio::join!(send, receive);
    }

    #[tokio::test]
    async fn a_message_that_ends_early_or_is_too_long_is_an_error() {
        let mut half: &[u8] = &[0, 0, 0, 9, b'"', b'S'];
        let error = read::<Event>(&mut half).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);

        let mut huge: &[u8] = &[0xff; 8];
        let error = read::<Event>(&mut huge).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
