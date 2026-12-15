use hcl::{Body, Expression};

use crate::errors::ConfigError;

/// Typed reads of attributes and blocks from a parsed HCL body.
pub(crate) struct HclReader;

impl HclReader {
    pub(crate) fn parse_body(text: &str) -> Result<Body, ConfigError> {
        hcl::parse(text).map_err(|e| ConfigError::Syntax(e.to_string()))
    }

    fn find_attr<'a>(body: &'a Body, key: &str) -> Option<&'a Expression> {
        body.attributes().find(|a| a.key() == key).map(|a| a.expr())
    }

    pub(crate) fn opt_str(body: &Body, key: &str) -> Result<Option<String>, ConfigError> {
        match Self::find_attr(body, key) {
            None => Ok(None),
            Some(Expression::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(ConfigError::Invalid(format!("`{key}` must be a string"))),
        }
    }

    pub(crate) fn req_str(body: &Body, key: &str) -> Result<String, ConfigError> {
        Self::opt_str(body, key)?
            .ok_or_else(|| ConfigError::Invalid(format!("`{key}` is required")))
    }

    pub(crate) fn opt_str_list(body: &Body, key: &str) -> Result<Option<Vec<String>>, ConfigError> {
        let bad = || ConfigError::Invalid(format!("`{key}` must be a list of strings"));
        match Self::find_attr(body, key) {
            None => Ok(None),
            Some(Expression::Array(items)) => items
                .iter()
                .map(|e| match e {
                    Expression::String(s) => Ok(s.clone()),
                    _ => Err(bad()),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(bad()),
        }
    }

    pub(crate) fn opt_bool(body: &Body, key: &str) -> Result<Option<bool>, ConfigError> {
        match Self::find_attr(body, key) {
            None => Ok(None),
            Some(Expression::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(ConfigError::Invalid(format!(
                "`{key}` must be true or false"
            ))),
        }
    }

    pub(crate) fn opt_u64(body: &Body, key: &str) -> Result<Option<u64>, ConfigError> {
        match Self::find_attr(body, key) {
            None => Ok(None),
            Some(Expression::Number(n)) => n
                .as_u64()
                .map(Some)
                .ok_or_else(|| ConfigError::Invalid(format!("`{key}` must be a whole number"))),
            Some(_) => Err(ConfigError::Invalid(format!("`{key}` must be a number"))),
        }
    }

    /// The single block of this name, if any. More than one is an error.
    pub(crate) fn single_block<'a>(
        body: &'a Body,
        name: &str,
    ) -> Result<Option<&'a Body>, ConfigError> {
        let mut it = body.blocks().filter(|b| b.identifier() == name);
        let first = it.next().map(|b| b.body());
        if it.next().is_some() {
            return Err(ConfigError::Invalid(format!(
                "`{name}` block appears more than once"
            )));
        }
        Ok(first)
    }

    /// Reject any attribute or block that is not in the allowed lists, so typos fail loudly.
    pub(crate) fn deny_unknown(
        body: &Body,
        scope: &str,
        attrs: &[&str],
        blocks: &[&str],
    ) -> Result<(), ConfigError> {
        for a in body.attributes() {
            if !attrs.contains(&a.key()) {
                return Err(ConfigError::Invalid(format!(
                    "unknown key `{}` in {scope}",
                    a.key()
                )));
            }
        }
        for b in body.blocks() {
            if !blocks.contains(&b.identifier()) {
                return Err(ConfigError::Invalid(format!(
                    "unknown block `{}` in {scope}",
                    b.identifier()
                )));
            }
        }
        Ok(())
    }
}
