use wayfinder::metrics::ProcessStats;

#[test]
fn rss_and_cpu_parse_from_proc_text() {
    let status = "Name:\twayfinder\nVmPeak:\t  20000 kB\nVmRSS:\t   12345 kB\nThreads:\t4\n";
    assert_eq!(ProcessStats::rss(status), Some(12345 * 1024));
    let stat = "4242 (way finder) S 1 4242 4242 0 -1 4194560 900 0 0 0 250 50 0 0 20 0 4 0 100 0 0";
    assert_eq!(ProcessStats::cpu(stat), Some(3.0));
    assert_eq!(ProcessStats::rss("Name:\tx\n"), None);
    assert_eq!(ProcessStats::cpu("garbage"), None);
}
