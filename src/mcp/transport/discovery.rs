//! Allow one discovery probe before rmcp's stateful handshake.

use rmcp::model::{JsonRpcVersion2_0, RequestId};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Probe {
    #[serde(rename = "jsonrpc")]
    _version: JsonRpcVersion2_0,
    id: RequestId,
    method: String,
    params: serde_json::Map<String, serde_json::Value>,
}

/// Replay ordinary input byte-for-byte, including any buffered follow-up frames.
pub(super) async fn handshake_input(
    input: impl AsyncRead + Unpin,
    output: &mut (impl AsyncWrite + Unpin),
) -> std::io::Result<impl AsyncRead + Unpin> {
    // Bound lookahead only. Larger initialize messages still go to rmcp intact.
    let mut input = BufReader::new(input);
    let mut first = Vec::new();
    (&mut input)
        .take(4096)
        .read_until(b'\n', &mut first)
        .await?;
    if let Some(probe) = first
        .strip_suffix(b"\n")
        // Serde also accepts positional arrays for structs.
        .filter(|line| line.trim_ascii_start().starts_with(b"{"))
        .and_then(|line| serde_json::from_slice::<Probe>(line).ok())
        .filter(|probe| probe.method == "server/discover" && probe.params.is_empty())
    {
        // We support the initialize handshake only. Signal legacy fallback
        // without advertising a stateless protocol or exposing server data.
        let reply = serde_json::json!({
            "jsonrpc": "2.0", "id": probe.id,
            "error": {"code": -32601, "message": "Method not found"}
        });
        output.write_all(format!("{reply}\n").as_bytes()).await?;
        output.flush().await?;
        first.clear();
    }
    Ok(std::io::Cursor::new(first).chain(input))
}
