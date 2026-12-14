use hickory_proto::rr::Name;

pub(super) struct NameMath;

impl NameMath {
    /// Case-insensitive, ignores the trailing dot.
    pub(super) fn same_name(a: &Name, b: &Name) -> bool {
        a.zone_of(b) && b.zone_of(a)
    }

    /// `anc` is a strict ancestor of `name`.
    pub(super) fn strict_ancestor(anc: &Name, name: &Name) -> bool {
        anc.zone_of(name) && !name.zone_of(anc)
    }

    pub(super) fn depth(n: &Name) -> usize {
        n.iter().count()
    }

    /// Number of labels the two names share, counted from the root.
    pub(super) fn common_suffix(a: &Name, b: &Name) -> usize {
        a.iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
            .count()
    }
}
