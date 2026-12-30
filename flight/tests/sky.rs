use super::*;

#[test]
fn dates_go_there_and_back() {
    for text in ["2000-02-29T23:59:59Z", "2027-12-31T00:00:00Z", "1999-03-01T12:30:15Z", "2100-01-01T00:00:01Z"] {
        assert_eq!(Epoch::parse(text, "epoch").unwrap().text(0.0), text);
    }
    assert_eq!(Epoch::parse("2028-02-28", "epoch").unwrap().text(2.0 * DAY), "2028-03-01T00:00:00Z");
    for wrong in ["2027-02-29", "2027-13-01", "2027-01-01T24:00:00Z", "2027-01-01T10:00:00+02:00", "tomorrow", ""] {
        assert!(Epoch::parse(wrong, "epoch").is_err(), "{wrong}");
    }
}
