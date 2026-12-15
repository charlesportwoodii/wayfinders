/// What one renewal check did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The certificate in KV has more than a third of its lifetime left.
    NotDue,
    /// The certificate in KV does not hold exactly this node's names. Nothing is issued.
    NamesDiffer,
    /// An earlier failure set a time before which no node issues.
    BackingOff,
    /// Another node holds the renewal lock.
    LockBusy,
    /// Another node renewed between this node's check and its lock.
    RenewedByOther,
    Issued,
    Failed(String),
}
