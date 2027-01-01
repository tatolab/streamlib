// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use url::Url;

const RTMP_PORT: u16 = 1935;
const RTMPS_PORT: u16 = 443;
/// A part of an address shorter than this is a flag or a count, and too common a word to hide.
const SHORTEST_CREDENTIAL_IN_PART_OF_AN_ADDRESS: usize = 4;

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

    /// `text` with the stream key taken out, and whatever else of the address may be a credential:
    /// the parts of a query, and what follows the application's first name.
    pub fn without_credentials(&self, text: &str) -> String {
        let credentials = self.credentials_longest_first();
        let mut cleaned = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(next) = rest.chars().next() {
            let credential = credentials
                .iter()
                .find(|credential| rest.starts_with(credential.as_str()));
            rest = if let Some(credential) = credential {
                cleaned.push_str("<hidden>");
                &rest[credential.len()..]
            } else {
                cleaned.push(next);
                &rest[next.len_utf8()..]
            };
        }
        cleaned
    }

    fn credentials_longest_first(&self) -> Vec<String> {
        let (stream_name, key_query) = split_at_the_query(&self.stream_key);
        let (app_path, app_query) = split_at_the_query(&self.app);
        let mut credentials: Vec<String> = app_path
            .split('/')
            .skip(1)
            .map(str::to_owned)
            .chain([key_query, app_query].into_iter().flat_map(query_values))
            .filter(|part| part.len() >= SHORTEST_CREDENTIAL_IN_PART_OF_AN_ADDRESS)
            .collect();
        credentials.extend([&self.stream_key, stream_name, app_query].map(str::to_owned));
        credentials.retain(|credential| !credential.is_empty());
        credentials.sort_by_key(|credential| std::cmp::Reverse(credential.len()));
        credentials
    }
}

fn split_at_the_query(text: &str) -> (&str, &str) {
    text.split_once('?').unwrap_or((text, ""))
}

/// Each value of `query`, as it is written and as it reads decoded.
fn query_values(query: &str) -> impl Iterator<Item = String> {
    let written = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(_, value)| value.to_owned());
    let decoded =
        url::form_urlencoded::parse(query.as_bytes()).map(|(_, value)| value.into_owned());
    written.chain(decoded)
}

#[cfg(test)]
mod tests;
