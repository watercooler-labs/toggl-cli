use crate::models::ResultWithDefaultError;
use reqwest::Url;
use std::env::{self, VarError};

const TOGGL_API_URL: &str = "https://track.toggl.com/api/v9";
const SERVER_ENV: &str = "TOGGL_API_URL";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    base_url: String,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            base_url: TOGGL_API_URL.to_string(),
        }
    }
}

impl Server {
    pub fn from_env() -> ResultWithDefaultError<Self> {
        match env::var(SERVER_ENV) {
            Ok(value) if !value.trim().is_empty() => Self::parse(value.trim()),
            Ok(_) | Err(VarError::NotPresent) => Ok(Self::default()),
            Err(VarError::NotUnicode(_)) => Err(invalid(format!("{SERVER_ENV} is not valid text"))),
        }
    }

    pub fn parse(value: &str) -> ResultWithDefaultError<Self> {
        let reject = |reason: &str| {
            invalid(format!(
                "Invalid {SERVER_ENV}: {reason}; expected a URL such as https://track.example.com/api/v9"
            ))
        };
        let url = Url::parse(value).map_err(|error| reject(&error.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(reject("the scheme must be http or https"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(reject("credentials are not allowed in the URL"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(reject("query strings and fragments are not allowed"));
        }
        Ok(Self {
            base_url: url.as_str().trim_end_matches('/').to_string(),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn is_default(&self) -> bool {
        self.base_url == TOGGL_API_URL
    }

    pub fn resolve(&self, path: &str) -> ResultWithDefaultError<String> {
        if path.starts_with("http://") || path.starts_with("https://") {
            let target = Url::parse(path).map_err(|_| invalid(format!("invalid URL: {path}")))?;
            let server = Url::parse(&self.base_url).expect("server URLs are validated");
            if target.origin() != server.origin() && !(is_toggl(&server) && is_toggl(&target)) {
                return Err(invalid(format!(
                    "URL origin {} is not allowed; use {}",
                    target.origin().ascii_serialization(),
                    server.origin().ascii_serialization()
                )));
            }
            return Ok(path.to_string());
        }
        if !path.starts_with('/') || path.starts_with("//") {
            return Err(invalid(format!(
                "invalid API path \"{path}\": expected a path starting with a single '/', \
                 e.g. \"/me/time_entries/current\""
            )));
        }
        let joined = format!("{}{path}", self.base_url);
        Url::parse(&joined)
            .map_err(|_| invalid(format!("invalid API path \"{path}\": not a valid URL")))?;
        Ok(joined)
    }
}

fn is_toggl(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url
            .domain()
            .is_some_and(|domain| domain == "toggl.com" || domain.ends_with(".toggl.com"))
}

fn invalid(message: String) -> Box<dyn std::error::Error + Send> {
    Box::new(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        message,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORTS: &str = "/reports/api/v3/workspace/1/search/time_entries";

    #[test]
    fn default_server_is_toggl() {
        let server = Server::default();
        assert_eq!(server.base_url(), "https://track.toggl.com/api/v9");
        assert!(server.is_default());
        assert_eq!(Server::parse(server.base_url()).unwrap(), server);
    }

    #[test]
    fn addresses_are_normalized() {
        for (input, expected) in [
            (
                "https://Track.Example.com/api/v9//",
                "https://track.example.com/api/v9",
            ),
            (
                "http://192.168.1.2:8080/api/v9",
                "http://192.168.1.2:8080/api/v9",
            ),
            ("https://example.com", "https://example.com"),
        ] {
            let server = Server::parse(input).unwrap();
            assert_eq!(server.base_url(), expected);
            assert!(!server.is_default());
        }
    }

    #[test]
    fn unusable_addresses_are_rejected() {
        for input in [
            "track.example.com/api/v9",
            "ftp://example.com/api/v9",
            "https://",
            "https://user@example.com/api/v9",
            "https://user:secret@example.com/api/v9",
            "https://example.com/api/v9?meta=true",
            "https://example.com/api/v9#top",
        ] {
            let error = Server::parse(input).unwrap_err().to_string();
            assert!(error.contains("TOGGL_API_URL"), "{input}: {error}");
            assert!(!error.contains("secret"), "{error}");
        }
    }

    #[test]
    fn only_secure_hosts_under_the_toggl_domain_are_toggl() {
        for (input, expected) in [
            ("https://track.toggl.com/api/v9", true),
            ("https://api.track.toggl.com/api/v9", true),
            ("https://track.eu.toggl.com/api/v9", true),
            ("http://track.toggl.com/api/v9", false),
            ("https://track.toggl.com:8443/api/v9", false),
            ("https://track.toggl.com.example.com/api/v9", false),
            ("https://eviltoggl.com/api/v9", false),
        ] {
            assert_eq!(is_toggl(&Url::parse(input).unwrap()), expected, "{input}");
        }
    }

    #[test]
    fn relative_paths_join_the_base_url() {
        let server = Server::parse("https://example.com/toggl/api/v9").unwrap();
        assert_eq!(
            server.resolve("/me/time_entries/current").unwrap(),
            "https://example.com/toggl/api/v9/me/time_entries/current"
        );
        assert!(
            server
                .resolve("/me/time entries")
                .unwrap()
                .ends_with("/me/time entries")
        );
        for path in ["me/time_entries", "//evil.com/me"] {
            assert!(server.resolve(path).is_err(), "{path}");
        }
    }

    #[test]
    fn absolute_urls_stay_on_the_selected_server() {
        let toggl = Server::default();
        let eu = Server::parse("https://track.eu.toggl.com/api/v9").unwrap();
        let custom = Server::parse("https://example.com:8443/api/v9").unwrap();
        for (server, origin, allowed) in [
            (&toggl, "https://api.track.toggl.com", true),
            (&toggl, "https://track.toggl.com", true),
            (&toggl, "http://api.track.toggl.com", false),
            (&toggl, "https://eviltoggl.com", false),
            (&eu, "https://track.eu.toggl.com", true),
            (&eu, "https://api.track.eu.toggl.com", true),
            (&toggl, "https://example.com:8443", false),
            (&custom, "https://example.com:8443", true),
            (&custom, "http://example.com:8443", false),
            (&custom, "https://example.com", false),
            (&custom, "https://api.track.toggl.com", false),
            (&custom, "https://example.com:8443@evil.com", false),
        ] {
            let url = format!("{origin}{REPORTS}");
            assert_eq!(server.resolve(&url).is_ok(), allowed, "{url}");
        }
    }
}
