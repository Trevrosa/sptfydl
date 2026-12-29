//! Traits for a http client for use with this library.
//!
//! Automatically implemented for `reqwest`.
//!
//! Copies a lot from from [`reqwest::RequestBuilder`], [`reqwest::Client`].

use std::fmt::{self, Debug};

use http::{HeaderMap, HeaderValue};
use reqwest::{IntoUrl, Response, header::HeaderName};
use serde::Serialize;
use thiserror::Error;

/// A trait for a http client.
///
/// Exists to allow alternate client implementations, like `reqwest-middleware`.
pub trait Client: Copy {
    /// Make a `GET` request to a URL.
    fn get(&self, url: impl IntoUrl) -> impl RequestBuilder;
    /// Make a `POST` request to a URL.
    fn post(&self, url: impl IntoUrl) -> impl RequestBuilder;
}

/// A [`Result`] with error type [`enum@Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// A wrapper over [`reqwest::Error`] to allow alternate implementations.
#[derive(Error, Debug)]
pub enum Error {
    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),
    #[error(transparent)]
    Other(#[from] Box<dyn std::error::Error + Send + Sync>),
}

/// Exists to allow alternate client implementations.
pub trait RequestBuilder {
    /// Send a JSON body.
    ///
    /// Serializes the value to JSON and sets resulting bytes as the body.
    ///
    /// Sets Content-Type header to application/json unless the header is already set.
    #[must_use]
    fn json<T: Serialize + ?Sized>(self, json: &T) -> Self;
    /// Modify the query string of the URL.
    ///
    /// Modifies the URL of this request, adding the parameters provided.
    /// This method appends and does not overwrite.
    #[must_use]
    fn query<T: Serialize + ?Sized>(self, query: &T) -> Self;
    /// Add a set of `headers` to the existing ones in this `request`.
    #[must_use]
    fn headers(self, headers: HeaderMap) -> Self;
    /// Add a `header` to this request.
    #[must_use]
    fn header<K, V>(self, key: K, value: V) -> Self
    where
        HeaderName: TryFrom<K>,
        <HeaderName as TryFrom<K>>::Error: Into<http::Error>,
        HeaderValue: TryFrom<V>,
        <HeaderValue as TryFrom<V>>::Error: Into<http::Error>;
    /// Send a form body.
    ///
    /// Sets the body to the url encoded serialization of the passed value,
    /// and also sets the `Content-Type: application/x-www-form-urlencoded`
    /// header.
    #[must_use]
    fn form<T: Serialize + ?Sized>(self, form: &T) -> Self;
    /// Enable HTTP bearer authentication.
    #[must_use]
    fn bearer_auth<T: fmt::Display>(self, token: T) -> Self;
    /// Constructs the Request and sends it to the target URL, returning a
    /// future Response.
    fn send(self) -> impl Future<Output = Result<Response>> + Send;
}

impl Client for &reqwest::Client {
    fn get(&self, url: impl IntoUrl) -> impl RequestBuilder {
        reqwest::Client::get(self, url)
    }
    fn post(&self, url: impl IntoUrl) -> impl RequestBuilder {
        reqwest::Client::post(self, url)
    }
}

macro_rules! reqwest_like_impl {
    ($type:ty) => {
        impl RequestBuilder for $type {
            fn json<T: Serialize + ?Sized>(self, json: &T) -> Self {
                self.json(json)
            }
            fn header<K, V>(self, key: K, value: V) -> Self
            where
                HeaderName: TryFrom<K>,
                <HeaderName as TryFrom<K>>::Error: Into<http::Error>,
                HeaderValue: TryFrom<V>,
                <HeaderValue as TryFrom<V>>::Error: Into<http::Error>,
            {
                self.header(key, value)
            }
            fn query<T: Serialize + ?Sized>(self, query: &T) -> Self {
                self.query(query)
            }
            fn headers(self, headers: HeaderMap) -> Self {
                self.headers(headers)
            }
            fn form<T: Serialize + ?Sized>(self, form: &T) -> Self {
                self.form(form)
            }
            fn bearer_auth<T: fmt::Display>(self, token: T) -> Self {
                self.bearer_auth(token)
            }
            async fn send(self) -> crate::client::Result<Response> {
                Ok(self.send().await?)
            }
        }
    };
}

reqwest_like_impl!(reqwest::RequestBuilder);

#[cfg(feature = "reqwest-middleware")]
mod reqwest_middleware {
    use std::fmt;

    use http::{HeaderMap, HeaderName, HeaderValue};
    use reqwest::{IntoUrl, Response};
    use reqwest_middleware::{ClientWithMiddleware, Error as RqwMiError};
    use serde::Serialize;

    use super::{Client, Error, RequestBuilder};

    impl From<RqwMiError> for Error {
        fn from(value: reqwest_middleware::Error) -> Self {
            match value {
                RqwMiError::Reqwest(err) => Self::Reqwest(err),
                RqwMiError::Middleware(err) => Self::Other(err.into_boxed_dyn_error()),
            }
        }
    }

    reqwest_like_impl!(reqwest_middleware::RequestBuilder);

    impl Client for &ClientWithMiddleware {
        fn get(&self, url: impl IntoUrl) -> impl RequestBuilder {
            ClientWithMiddleware::get(self, url)
        }
        fn post(&self, url: impl IntoUrl) -> impl RequestBuilder {
            ClientWithMiddleware::post(self, url)
        }
    }
}
