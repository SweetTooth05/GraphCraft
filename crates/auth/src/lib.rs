//! OIDC identity, PKCE, sessions and workspace RBAC for GraphCraft.
//!
//! The crate is deliberately synchronous and dependency-light. It implements
//! the Authorization Code flow with PKCE S256 for Okta, Microsoft Entra, Google
//! and generic OpenID Connect providers:
//!
//! * discovery is read from `<issuer>/.well-known/openid-configuration`;
//! * authorization and token endpoints come from discovery;
//! * ID tokens are verified with RS256 against the provider JWKS;
//! * `iss`, `aud`, `exp`, `iat` and `nonce` are validated;
//! * email, name and groups can be filled from the UserInfo endpoint;
//! * sessions are opaque, server-side and expire.
//!
//! Error values never contain authorization codes, tokens or client secrets.

mod engine;
mod error;
mod identity;
mod jwt;
mod pkce;
mod provider;
mod rbac;

pub use engine::{AuthEngine, LoginStart};
pub use error::AuthError;
pub use identity::{Identity, Session};
pub use provider::{Provider, ProviderInfo, ProviderKind};
pub use rbac::{Capability, Role, role_from_groups};
