//! Structured application-input validation.
//!
//! Rust and serde establish the input's shape. This module handles business
//! rules after deserialization: required text, character lengths, plausible
//! email syntax, comparisons, allowed values, and application-defined checks.

use std::cmp::Ordering::{Equal, Greater, Less};
use std::collections::BTreeMap;
use std::fmt;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::Error;

#[cfg(test)]
#[path = "tests/validation.rs"]
mod tests;

/// The status used when typed input is readable but violates business rules.
pub const VALIDATION_STATUS: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;

/// Field names mapped to one or more user-facing messages.
///
/// A `BTreeMap` makes the JSON and display order deterministic. One field can
/// carry several messages so callers can render all failures or only `first`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ValidationErrors {
    fields: BTreeMap<String, Vec<String>>,
}

impl ValidationErrors {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one failure. Dotted and indexed field names are allowed.
    pub fn add(&mut self, field: impl Into<String>, message: impl Into<String>) -> &mut Self {
        let field = field.into();
        assert!(
            valid_field(&field),
            "validation field names cannot be empty or contain a NUL byte"
        );
        let message = message.into();
        assert!(
            !message.trim().is_empty(),
            "validation messages cannot be empty"
        );
        self.fields.entry(field).or_default().push(message);
        self
    }

    pub fn has(&self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    pub fn field(&self, field: &str) -> Option<&[String]> {
        self.fields.get(field).map(Vec::as_slice)
    }

    pub fn first(&self, field: &str) -> Option<&str> {
        self.field(field)
            .and_then(|messages| messages.first())
            .map(String::as_str)
    }

    pub fn fields(&self) -> &BTreeMap<String, Vec<String>> {
        &self.fields
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Number of fields with at least one failure.
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// Return success when empty, or the collected failures otherwise.
    pub fn into_result(self) -> ValidationResult {
        if self.is_empty() { Ok(()) } else { Err(self) }
    }
}

impl fmt::Display for ValidationErrors {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut messages = self.fields.values().flatten();
        if let Some(first) = messages.next() {
            formatter.write_str(first)?;
            for message in messages {
                write!(formatter, " {message}")?;
            }
            Ok(())
        } else {
            formatter.write_str("The given data was invalid.")
        }
    }
}

/// Ordinary `route.rs` handlers can return `Result<T, ValidationErrors>` and
/// receive the same 422 JSON contract as an RPC.
impl IntoResponse for ValidationErrors {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({
            "error": self.to_string(),
            "errors": self.fields,
        });
        if let Some(request_id) = crate::observability::request_id() {
            body["requestId"] = serde_json::Value::String(request_id.to_string());
        }
        let mut response = (VALIDATION_STATUS, Json(body)).into_response();
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
        response
    }
}

/// A validation operation's result.
pub type ValidationResult<T = ()> = std::result::Result<T, ValidationErrors>;

/// Implement on an application input type when its rules belong with the
/// type and are reused by more than one handler.
pub trait Validate {
    fn validate(&self) -> ValidationResult;
}

/// Collect several field-rule failures in one pass.
///
/// A message names its field the way a person reads it, never by its wire
/// name: `full_name` is "Full name" unless [`Validator::label`] gave it
/// another, so `required("full_name", …)` says "Full name is required." The
/// field the message is filed under stays the wire name, which is what a
/// form matches its inputs by.
#[derive(Debug, Default)]
pub struct Validator {
    errors: ValidationErrors,
    labels: BTreeMap<String, String>,
}

impl Validator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn errors(&self) -> &ValidationErrors {
        &self.errors
    }

    pub fn errors_mut(&mut self) -> &mut ValidationErrors {
        &mut self.errors
    }

    /// Name `field` as `label` in every message a later rule writes about
    /// it — "Email address" for `email`, a translated name in a localized
    /// form. A field with no label is named by [`humanize`].
    pub fn label(&mut self, field: &str, label: impl Into<String>) -> &mut Self {
        self.labels.insert(field.to_string(), label.into());
        self
    }

    /// The name a message gives `field`.
    fn name(&self, field: &str) -> String {
        self.labels
            .get(field)
            .cloned()
            .unwrap_or_else(|| humanize(field))
    }

    pub fn required(&mut self, field: &str, value: &str) -> &mut Self {
        if value.trim().is_empty() {
            let message = format!("{} is required.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    pub fn required_option<T>(&mut self, field: &str, value: &Option<T>) -> &mut Self {
        if value.is_none() {
            let message = format!("{} is required.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    /// Character length, not UTF-8 byte length. Empty values are optional;
    /// combine this with [`Self::required`] when they are not.
    pub fn min_chars(&mut self, field: &str, value: &str, minimum: usize) -> &mut Self {
        if !value.is_empty() && value.chars().count() < minimum {
            let message = format!(
                "{} must be at least {minimum} characters.",
                self.name(field)
            );
            self.errors.add(field, message);
        }
        self
    }

    pub fn max_chars(&mut self, field: &str, value: &str, maximum: usize) -> &mut Self {
        if !value.is_empty() && value.chars().count() > maximum {
            let message = format!("{} must not exceed {maximum} characters.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    /// A deliberately modest syntax check, not proof that mail can arrive.
    /// Empty values are left to [`Self::required`].
    pub fn email(&mut self, field: &str, value: &str) -> &mut Self {
        let value = value.trim();
        let plausible = value.is_empty()
            || (value.len() >= 3
                && value.matches('@').count() == 1
                && !value.starts_with('@')
                && !value.ends_with('@')
                && !value.contains(char::is_whitespace));
        if !plausible {
            let message = format!("{} must be a valid email address.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    /// `value` must equal `expected`, the value of the field named `other` —
    /// a confirmation against its password.
    pub fn same(&mut self, field: &str, value: &str, other: &str, expected: &str) -> &mut Self {
        if value != expected {
            let message = format!(
                "{} must match {}.",
                self.name(field),
                lowercase_first(&self.name(other))
            );
            self.errors.add(field, message);
        }
        self
    }

    pub fn one_of<T: PartialEq>(&mut self, field: &str, value: &T, allowed: &[T]) -> &mut Self {
        if !allowed.contains(value) {
            let message = format!("{} contains an unsupported value.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    pub fn min_value<T: PartialOrd + fmt::Display>(
        &mut self,
        field: &str,
        value: &T,
        minimum: T,
    ) -> &mut Self {
        // A NaN is on neither side of a bound, and is refused by both.
        if !matches!(value.partial_cmp(&minimum), Some(Greater | Equal)) {
            let message = format!("{} must be at least {minimum}.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    pub fn max_value<T: PartialOrd + fmt::Display>(
        &mut self,
        field: &str,
        value: &T,
        maximum: T,
    ) -> &mut Self {
        if !matches!(value.partial_cmp(&maximum), Some(Less | Equal)) {
            let message = format!("{} must not exceed {maximum}.", self.name(field));
            self.errors.add(field, message);
        }
        self
    }

    /// Add an application-specific rule without leaving the collection flow.
    pub fn check(&mut self, field: &str, passes: bool, message: impl Into<String>) -> &mut Self {
        if !passes {
            self.errors.add(field, message);
        }
        self
    }

    pub fn finish(self) -> ValidationResult {
        self.errors.into_result()
    }

    pub fn validated<T>(self, value: T) -> ValidationResult<T> {
        self.finish().map(|()| value)
    }
}

/// A wire name as a person reads it: separators become spaces and the first
/// letter is capitalized. `full_name` is "Full name", `billingAddress.city`
/// is "Billing address city", `items[0].sku` is "Items 1 sku" — an index
/// counted from one, as a person counts rows.
///
/// ```
/// assert_eq!(rahti::validation::humanize("full_name"), "Full name");
/// assert_eq!(rahti::validation::humanize("postalCode"), "Postal code");
/// ```
pub fn humanize(field: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    let flush = |word: &mut String, words: &mut Vec<String>| {
        if !word.is_empty() {
            words.push(std::mem::take(word));
        }
    };
    for character in field.chars() {
        if character.is_alphanumeric() {
            if character.is_uppercase() && previous_lower {
                flush(&mut word, &mut words);
            }
            previous_lower = character.is_lowercase() || character.is_ascii_digit();
            word.extend(character.to_lowercase());
        } else {
            previous_lower = false;
            flush(&mut word, &mut words);
        }
    }
    flush(&mut word, &mut words);

    // An index is counted from one.
    let words: Vec<String> = words
        .into_iter()
        .map(|word| match word.parse::<u64>() {
            Ok(index) if field.contains('[') || field.contains('.') => (index + 1).to_string(),
            _ => word,
        })
        .collect();
    if words.is_empty() {
        return field.to_string();
    }
    let mut text = words.join(" ");
    if let Some(first) = text.chars().next() {
        let upper: String = first.to_uppercase().collect();
        text.replace_range(..first.len_utf8(), &upper);
    }
    text
}

/// "Password" in the middle of a sentence is "password". A label written by
/// the application with an inner capital — "PIN", "Postal code (US)" — keeps
/// its case, because it is not a capital a sentence start put there.
fn lowercase_first(name: &str) -> String {
    let mut characters = name.chars();
    match (characters.next(), characters.next()) {
        (Some(first), Some(second)) if first.is_uppercase() && !second.is_uppercase() => {
            let mut text: String = first.to_lowercase().collect();
            text.push(second);
            text.extend(characters);
            text
        }
        _ => name.to_string(),
    }
}

impl From<ValidationErrors> for Error {
    fn from(errors: ValidationErrors) -> Self {
        let message = errors.to_string();
        Error::new(VALIDATION_STATUS, message)
            .with_details(serde_json::json!({ "errors": errors.fields }))
    }
}

fn valid_field(field: &str) -> bool {
    !field.trim().is_empty() && !field.contains('\0')
}
