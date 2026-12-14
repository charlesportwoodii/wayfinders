/// The login form as a browser sees it: the pre-session cookie and the hidden token.
pub struct LoginPage {
    pub cookie: String,
    pub csrf: String,
}
