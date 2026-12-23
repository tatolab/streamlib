// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use url::Url;

const RTMP_PORT: u16 = 1935;
const RTMPS_PORT: u16 = 443;

/// Where a live stream is sent: a service's server URL and the stream key it gave.
///
/// It has no `Debug`, because the stream key is a credential.
#[derive(Clone, PartialEq, Eq)]
pub struct RtmpIngestAddress {
    pub over_tls: bool,
    pub host: String,
    pub port: u16,
    /// The application on the server, as `connect` names it.
    pub app: String,
    /// The server's URL as `connect` repeats it, with no stream key.
    pub tc_url: String,
    pub stream_key: String,
}

/// A server URL or a stream key nothing can be sent to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RtmpIngestAddressRefusal {
    #[error("`server_url` is not a URL: {0}")]
    NotAUrl(String),
    #[error("`server_url` starts with `{0}://`; it takes `rtmp://` or `rtmps://`")]
    NotRtmp(String),
    #[error("`server_url` names no server")]
    NoHost,
    #[error("`server_url` carries a user name or password, which this publisher does not send")]
    CarriesALogin,
    #[error(
        "`server_url` names no application after the server, such as the `live` of \
         `rtmp://example.com/live`"
    )]
    NoApplication,
    #[error("`stream_key` holds a space or a line break; copy the key again")]
    StreamKeyHoldsWhitespace,
}

impl RtmpIngestAddress {
    /// The address `server_url` and `stream_key` give, each with the space around it dropped.
    pub fn parse(server_url: &str, stream_key: &str) -> Result<Self, RtmpIngestAddressRefusal> {
        let url = Url::parse(server_url.trim())
            .map_err(|failure| RtmpIngestAddressRefusal::NotAUrl(failure.to_string()))?;
        let (over_tls, default_port) = match url.scheme() {
            "rtmp" => (false, RTMP_PORT),
            "rtmps" => (true, RTMPS_PORT),
            other => return Err(RtmpIngestAddressRefusal::NotRtmp(other.to_owned())),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err(RtmpIngestAddressRefusal::CarriesALogin);
        }
        let host_in_the_url = url
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or(RtmpIngestAddressRefusal::NoHost)?;
        let mut app = url.path().trim_matches('/').to_owned();
        if app.is_empty() {
            return Err(RtmpIngestAddressRefusal::NoApplication);
        }
        if let Some(query) = url.query() {
            app = format!("{app}?{query}");
        }
        let stream_key = stream_key.trim();
        if stream_key.contains(char::is_whitespace) {
            return Err(RtmpIngestAddressRefusal::StreamKeyHoldsWhitespace);
        }
        let port = url.port().unwrap_or(default_port);
        let port_in_the_tc_url = if port == default_port {
            String::new()
        } else {
            format!(":{port}")
        };
        Ok(Self {
            over_tls,
            host: host_in_the_url
                .trim_start_matches('[')
                .trim_end_matches(']')
                .to_owned(),
            port,
            tc_url: format!(
                "{}://{host_in_the_url}{port_in_the_tc_url}/{app}",
                url.scheme()
            ),
            app,
            stream_key: stream_key.to_owned(),
        })
    }

    /// `text` with the stream key, and any part of the application a query carries, taken out.
    pub fn without_credentials(&self, text: &str) -> String {
        let mut text = text.to_owned();
        let query = self.app.split_once('?').map_or("", |(_, query)| query);
        let stream_name = self.stream_key.split('?').next().unwrap_or("");
        for credential in [self.stream_key.as_str(), stream_name, query] {
            if !credential.is_empty() {
                text = text.replace(credential, "<hidden>");
            }
        }
        text
    }
}

#[cfg(test)]
mod tests;
