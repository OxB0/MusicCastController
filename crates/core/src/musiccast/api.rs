use serde_json::Value;
use std::net::IpAddr;
use std::time::Duration;

pub type Query = Vec<(String, String)>;

#[derive(Debug)]
pub enum ApiError {
    /// No usable answer: off, unplugged, or out of Wi-Fi range.
    Unreachable(String),
    /// The receiver answered, but would not do it.
    Refused(i64),
    Invalid(&'static str),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::Unreachable(_) => "The receiver is not answering.",
            Self::Invalid(why) => why,
            Self::Refused(code) => match code {
                1 => "The receiver is still starting up.",
                3 | 4 => "The receiver does not support this right now.",
                5 => "Not available with the current input or while the room is off.",
                6 => "The receiver is busy starting playback.",
                100 => "This service needs you to sign in from Yamaha's app first.",
                112 => "This is not possible while rooms are linked.",
                other => return write!(f, "The receiver refused (code {other})."),
            },
        };
        f.write_str(text)
    }
}
impl std::error::Error for ApiError {}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(3))
        .no_proxy()
        .build()
        .expect("build HTTP client")
}

pub async fn call(
    http: &reqwest::Client,
    address: IpAddr,
    event_port: u16,
    path: &str,
    query: &Query,
    body: Option<&Value>,
) -> Result<Value, ApiError> {
    let valid = !path.is_empty()
        && path.split('/').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
    if !valid {
        return Err(ApiError::Invalid("Not a receiver command."));
    }
    let url = format!("http://{address}/YamahaExtendedControl/v1/{path}");
    let request = match body {
        Some(body) => http.post(url).json(body),
        None => http.get(url).query(query),
    };
    // These headers subscribe this computer to change notifications. The
    // app name is the literal value Yamaha's interface requires.
    let reply = request
        .header("X-AppName", "MusicCast/1.0")
        .header("X-AppPort", event_port.to_string())
        .send()
        .await
        .map_err(|e| ApiError::Unreachable(e.to_string()))?;
    let value: Value = reply.json().await.map_err(|e| ApiError::Unreachable(e.to_string()))?;
    match value["response_code"].as_i64() {
        Some(0) => Ok(value),
        Some(code) => Err(ApiError::Refused(code)),
        None => Err(ApiError::Unreachable("malformed answer".into())),
    }
}
