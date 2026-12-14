/// A signed-in session: the cookie to send back and the CSRF token for forms.
pub struct Session {
    pub cookie: String,
    pub csrf: String,
}
