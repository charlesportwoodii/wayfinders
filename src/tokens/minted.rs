/// A newly issued token. `token` is the only copy of the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Minted {
    pub id: String,
    pub token: String,
}
