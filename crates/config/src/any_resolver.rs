//! `AnyResolver` — bridges `google.protobuf.Any` to `TypedExtensionConfig`.
//!
//! In xDS, extension configs are carried as `Any` payloads: a `type_url` string
//! plus serialized proto bytes. Our registry expects `TypedExtensionConfig`: a `type_url`
//! string plus `serde_json::Value`. The `AnyResolver` decodes `Any` bytes into
//! the known proto message type, then serializes it to JSON via prost-serde.
//!
//! # Pattern (axum monomorphization → type erasure)
//!
//! At registration time, the concrete `Message` type is monomorphized into a
//! closure that captures `Message::decode` and `serde_json::to_value`. The
//! closure is erased behind `Box<dyn Fn>`. At resolve time, only the `type_url`
//! is needed to look up and invoke the correct decoder.

use prost::Message;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use xuma_core::MatcherError;

use crate::xds::r#type::matcher::v3::matcher::OnMatch;

/// xDS `ListStringMatcher`, which loads as an `or` of its patterns (D-079).
pub const STRING_LIST: &str = "xds.type.matcher.v3.ListStringMatcher";

/// Type-erased decoder: proto bytes → `serde_json::Value`.
type BoxedDecoder = Box<dyn Fn(&[u8]) -> Result<serde_json::Value, MatcherError> + Send + Sync>;

/// Type-erased encoder: `serde_json::Value` → proto bytes.
///
/// The inverse of [`BoxedDecoder`], and registered by the same call, so the set
/// of readable types and the set of writable types cannot drift apart.
type BoxedEncoder = Box<dyn Fn(serde_json::Value) -> Result<Vec<u8>, MatcherError> + Send + Sync>;

/// Builder for constructing an [`AnyResolver`].
///
/// Register known proto message types, then call [`build()`](Self::build)
/// to produce an immutable resolver.
pub struct AnyResolverBuilder {
    codecs: HashMap<String, Codec>,
}

/// Both directions for one registered message type.
struct Codec {
    decode: BoxedDecoder,
    encode: BoxedEncoder,
    /// Set for a [`TreeMessage`].
    split: Option<BoxedSplitter>,
}

/// One entry of a custom tree: its label in a trace, and its outcome.
pub type TreeEntry = (String, Option<OnMatch>);

/// Type-erased [`TreeMessage`] reader: the config of the lookup, and the entries.
type BoxedSplitter =
    Box<dyn Fn(&[u8]) -> Result<(serde_json::Value, Vec<TreeEntry>), MatcherError> + Send + Sync>;

/// A message a tree's `customMatch` can hold. It carries an `OnMatch` per
/// entry, which the tree keeps and the lookup never sees.
pub trait TreeMessage {
    /// Take the entries out, in the order the lookup numbers them.
    fn take_entries(&mut self) -> Vec<TreeEntry>;
}

impl TreeMessage for crate::xds::r#type::matcher::v3::Int64RangeMatcher {
    fn take_entries(&mut self) -> Vec<TreeEntry> {
        self.range_matchers
            .iter_mut()
            .map(|m| {
                let ranges: Vec<_> = m
                    .ranges
                    .iter()
                    .map(|r| format!("[{}, {})", r.start, r.end))
                    .collect();
                (ranges.join(", "), m.on_match.take())
            })
            .collect()
    }
}

fn decode<T: Message + Default>(url: &str, bytes: &[u8]) -> Result<T, MatcherError> {
    T::decode(bytes).map_err(|e| MatcherError::InvalidConfig {
        source: format!("proto decode failed for {url}: {e}"),
    })
}

fn to_json<T: Serialize>(url: &str, msg: &T) -> Result<serde_json::Value, MatcherError> {
    serde_json::to_value(msg).map_err(|e| MatcherError::InvalidConfig {
        source: format!("proto-to-json failed for {url}: {e}"),
    })
}

impl AnyResolverBuilder {
    /// Create a new empty builder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            codecs: HashMap::new(),
        }
    }

    /// Register a proto message type with its type URL.
    ///
    /// The type must implement `prost::Message` (binary) and both serde halves
    /// (JSON, via prost-serde). One call installs both directions: bytes → JSON
    /// for reading an `Any` off the wire, and JSON → bytes for packing a
    /// canonical protojson `@type` object. A type is therefore never readable
    /// but unwritable, or the reverse.
    ///
    /// The URL may be given with or without the `type.googleapis.com/` prefix;
    /// lookups normalize both.
    #[must_use]
    pub fn register<T>(mut self, type_url: &str) -> Self
    where
        T: Message + Serialize + DeserializeOwned + Default + 'static,
    {
        let url = strip_type_prefix(type_url).to_owned();
        let decode_url = url.clone();
        let encode_url = url.clone();
        self.codecs.insert(
            url,
            Codec {
                decode: Box::new(move |bytes: &[u8]| {
                    to_json(&decode_url, &decode::<T>(&decode_url, bytes)?)
                }),
                encode: Box::new(move |value: serde_json::Value| {
                    let msg: T =
                        serde_json::from_value(value).map_err(|e| MatcherError::InvalidConfig {
                            source: format!("json-to-proto failed for {encode_url}: {e}"),
                        })?;
                    Ok(msg.encode_to_vec())
                }),
                split: None,
            },
        );
        self
    }

    /// Register a message for a tree's `customMatch`.
    #[must_use]
    pub fn register_tree<T>(self, type_url: &str) -> Self
    where
        T: TreeMessage + Message + Serialize + DeserializeOwned + Default + 'static,
    {
        let url = strip_type_prefix(type_url).to_owned();
        let mut this = self.register::<T>(&url);
        let codec = this.codecs.get_mut(&url).expect("registered above");
        codec.split = Some(Box::new(move |bytes| {
            let mut msg = decode::<T>(&url, bytes)?;
            let entries = msg.take_entries();
            Ok((to_json(&url, &msg)?, entries))
        }));
        this
    }

    /// Register the messages every domain can use to compare a value: the
    /// types of [`xuma_core::register_core_matchers`], and [`STRING_LIST`].
    #[must_use]
    pub fn register_core_matchers(self) -> Self {
        use crate::{xds::r#type::matcher::v3 as xds, xuma::core::v1 as xuma};

        self.register::<xuma::BoolMatcher>("xuma.core.v1.BoolMatcher")
            .register::<xuma::Int64Matcher>("xuma.core.v1.Int64Matcher")
            .register::<xds::ListStringMatcher>(STRING_LIST)
            .register_tree::<xds::Int64RangeMatcher>("xds.type.matcher.v3.Int64RangeMatcher")
    }

    /// Freeze the resolver.
    #[must_use]
    pub fn build(self) -> AnyResolver {
        AnyResolver {
            codecs: self.codecs,
        }
    }
}

impl Default for AnyResolverBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// Immutable resolver for `google.protobuf.Any` payloads.
///
/// Converts proto binary `Any` into `TypedExtensionConfig` (type_url + JSON value)
/// for consumption by the x.uma [`Registry`](xuma_core::Registry).
pub struct AnyResolver {
    codecs: HashMap<String, Codec>,
}

impl AnyResolver {
    /// Resolve a proto `TypedExtensionConfig` into x.uma's [`TypedExtensionConfig`](xuma_core::TypedExtensionConfig).
    ///
    /// Extracts the `type_url` from the `Any` payload (stripping the
    /// `type.googleapis.com/` prefix if present), decodes the bytes using
    /// the registered decoder, and returns a `TypedExtensionConfig`.
    ///
    /// # Errors
    ///
    /// - [`MatcherError::UnknownTypeUrl`] if no decoder is registered
    /// - [`MatcherError::InvalidConfig`] if decoding or JSON conversion fails
    pub fn resolve(
        &self,
        config: &crate::xds::core::v3::TypedExtensionConfig,
    ) -> Result<xuma_core::TypedExtensionConfig, MatcherError> {
        let (type_url, value) = payload(config)?;

        let json_value = (self.codec(type_url)?.decode)(value)?;
        Ok(xuma_core::TypedExtensionConfig {
            name: config.name.clone(),
            type_url: type_url.to_owned(),
            config: json_value,
        })
    }

    /// Resolve a tree's `customMatch` into its lookup and its entries.
    ///
    /// # Errors
    ///
    /// As [`resolve`](Self::resolve), plus [`MatcherError::InvalidConfig`] if
    /// the type is not one a tree can hold.
    pub fn resolve_tree(
        &self,
        config: &crate::xds::core::v3::TypedExtensionConfig,
    ) -> Result<(xuma_core::TypedExtensionConfig, Vec<TreeEntry>), MatcherError> {
        let (type_url, value) = payload(config)?;
        let split =
            self.codec(type_url)?
                .split
                .as_ref()
                .ok_or_else(|| MatcherError::InvalidConfig {
                    source: format!("matcherTree: 'customMatch' cannot be a {type_url}"),
                })?;
        let (json, entries) = split(value)?;
        let lookup = xuma_core::TypedExtensionConfig {
            name: config.name.clone(),
            type_url: type_url.to_owned(),
            config: json,
        };
        Ok((lookup, entries))
    }

    /// Whether a payload of this type holds `Any`s of its own to pack.
    pub(crate) fn is_tree(&self, type_url: &str) -> bool {
        self.codecs
            .get(strip_type_prefix(type_url))
            .is_some_and(|codec| codec.split.is_some())
    }

    /// Whether a type is registered under this URL.
    #[must_use]
    pub fn contains(&self, type_url: &str) -> bool {
        self.codecs.contains_key(strip_type_prefix(type_url))
    }

    /// Encode a canonical protojson payload into proto binary.
    ///
    /// Used by [`pack`](Self::pack) to turn an `@type` object into the bytes an
    /// `Any` carries.
    ///
    /// # Errors
    ///
    /// - [`MatcherError::UnknownTypeUrl`] if no type is registered
    /// - [`MatcherError::InvalidConfig`] if the JSON does not fit the message
    pub(crate) fn encode_json(
        &self,
        type_url: &str,
        value: serde_json::Value,
    ) -> Result<Vec<u8>, MatcherError> {
        (self.codec(strip_type_prefix(type_url))?.encode)(value)
    }

    fn codec(&self, type_url: &str) -> Result<&Codec, MatcherError> {
        self.codecs
            .get(type_url)
            .ok_or_else(|| MatcherError::UnknownTypeUrl {
                type_url: type_url.to_owned(),
                registry: "any_resolver",
                available: self.codecs.keys().cloned().collect(),
            })
    }

    /// Returns the number of registered types.
    #[must_use]
    pub fn len(&self) -> usize {
        self.codecs.len()
    }

    /// Returns `true` if no types are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.codecs.is_empty()
    }
}

/// The type URL, without its prefix, and the bytes an extension config holds.
pub(crate) fn payload(
    config: &crate::xds::core::v3::TypedExtensionConfig,
) -> Result<(&str, &[u8]), MatcherError> {
    let any = config
        .typed_config
        .as_ref()
        .ok_or_else(|| MatcherError::InvalidConfig {
            source: format!("TypedExtensionConfig '{}' has no typed_config", config.name),
        })?;
    Ok((strip_type_prefix(&any.type_url), &any.value))
}

/// Strip the `type.googleapis.com/` prefix from a type URL.
///
/// xDS type URLs can be fully qualified (`type.googleapis.com/xuma.http.v1.HeaderInput`)
/// or short (`xuma.http.v1.HeaderInput`). We normalize to the short form.
pub(crate) fn strip_type_prefix(url: &str) -> &str {
    url.strip_prefix("type.googleapis.com/").unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    #[test]
    fn resolve_header_input() {
        let resolver = AnyResolverBuilder::new()
            .register::<crate::xuma::http::v1::HeaderInput>("xuma.http.v1.HeaderInput")
            .build();

        // Encode a HeaderInput proto to bytes
        let header_input = crate::xuma::http::v1::HeaderInput {
            name: "content-type".into(),
            ..Default::default()
        };
        let bytes = header_input.encode_to_vec();

        // Wrap in TypedExtensionConfig
        let config = crate::xds::core::v3::TypedExtensionConfig {
            name: "test".into(),
            typed_config: Some(prost_types::Any {
                type_url: "type.googleapis.com/xuma.http.v1.HeaderInput".into(),
                value: bytes.into(),
            }),
        };

        let typed = resolver.resolve(&config).unwrap();
        assert_eq!(typed.type_url, "xuma.http.v1.HeaderInput");
        assert_eq!(typed.config["name"], "content-type");
    }

    #[test]
    fn resolve_short_type_url() {
        let resolver = AnyResolverBuilder::new()
            .register::<crate::xuma::core::v1::MapInput>("xuma.core.v1.MapInput")
            .build();

        let input = crate::xuma::core::v1::MapInput {
            key: "key".into(),
            ..Default::default()
        };

        let config = crate::xds::core::v3::TypedExtensionConfig {
            name: "test".into(),
            typed_config: Some(prost_types::Any {
                type_url: "xuma.core.v1.MapInput".into(),
                value: input.encode_to_vec().into(),
            }),
        };

        let typed = resolver.resolve(&config).unwrap();
        assert_eq!(typed.type_url, "xuma.core.v1.MapInput");
        assert_eq!(typed.config["key"], "key");
    }

    #[test]
    fn resolve_empty_message() {
        let resolver = AnyResolverBuilder::new()
            .register::<crate::xuma::http::v1::PathInput>("xuma.http.v1.PathInput")
            .build();

        let config = crate::xds::core::v3::TypedExtensionConfig {
            name: "path".into(),
            typed_config: Some(prost_types::Any {
                type_url: "xuma.http.v1.PathInput".into(),
                value: vec![].into(), // empty message = zero bytes
            }),
        };

        let typed = resolver.resolve(&config).unwrap();
        assert_eq!(typed.type_url, "xuma.http.v1.PathInput");
    }

    #[test]
    fn resolve_unknown_type_url_errors() {
        let resolver = AnyResolverBuilder::new().build();

        let config = crate::xds::core::v3::TypedExtensionConfig {
            name: "test".into(),
            typed_config: Some(prost_types::Any {
                type_url: "unknown.Type".into(),
                value: vec![].into(),
            }),
        };

        let err = resolver.resolve(&config).unwrap_err();
        assert!(matches!(err, MatcherError::UnknownTypeUrl { .. }));
    }

    #[test]
    fn resolve_missing_typed_config_errors() {
        let resolver = AnyResolverBuilder::new().build();

        let config = crate::xds::core::v3::TypedExtensionConfig {
            name: "test".into(),
            typed_config: None,
        };

        let err = resolver.resolve(&config).unwrap_err();
        assert!(matches!(err, MatcherError::InvalidConfig { .. }));
    }

    #[test]
    fn strip_type_prefix_works() {
        assert_eq!(
            strip_type_prefix("type.googleapis.com/xuma.http.v1.HeaderInput"),
            "xuma.http.v1.HeaderInput"
        );
        assert_eq!(
            strip_type_prefix("xuma.http.v1.HeaderInput"),
            "xuma.http.v1.HeaderInput"
        );
    }
}
