use super::pipe::Pipe;

/// Takes a query's ID out of a pipe's pending map when its caller stops waiting.
pub(super) struct Forget<'a> {
    pipe: &'a Pipe,
    id: u16,
}

impl<'a> Forget<'a> {
    pub(super) fn new(pipe: &'a Pipe, id: u16) -> Forget<'a> {
        Forget { pipe, id }
    }
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.pipe.forget(self.id);
    }
}
