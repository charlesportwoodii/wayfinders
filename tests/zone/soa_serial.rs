use chrono::NaiveDate;
use wayfinder::zone::SoaSerial;

#[test]
fn serial_next() {
    let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
    assert_eq!(SoaSerial::next(2025080101, d(2025, 8, 1)), 2025080102);
    assert_eq!(SoaSerial::next(2025080101, d(2026, 12, 6)), 2026120600);
    assert_eq!(SoaSerial::next(7, d(2026, 12, 6)), 8);
    assert_eq!(SoaSerial::next(2025080199, d(2025, 8, 1)), 2025080200);
}
