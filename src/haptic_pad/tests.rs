use super::*;

/// The haptic part of a pad's report descriptor: feature report 9 holds the
/// waveforms of numbers 3 and 4, their durations and the trigger; output
/// report 10 plays one.
#[rustfmt::skip]
const DESCRIPTOR: [u8; 87] = [
    0x05, 0x0e, 0x09, 0x01, 0xa1, 0x02, 0x85, 0x09, 0x09, 0x10, 0xa1, 0x02,
    0x05, 0x0a, 0x19, 0x03, 0x2a, 0x04, 0x00, 0x15, 0x00, 0x27, 0xff, 0xff,
    0x00, 0x00, 0x75, 0x10, 0x95, 0x02, 0xb1, 0x02, 0xc0, 0x05, 0x0e, 0x09,
    0x11, 0xa1, 0x02, 0x05, 0x0a, 0x19, 0x03, 0x29, 0x04, 0x75, 0x10, 0x95,
    0x02, 0xb1, 0x02, 0xc0, 0x05, 0x0e, 0x09, 0x20, 0x25, 0x04, 0x75, 0x08,
    0x95, 0x01, 0xb1, 0x02, 0x85, 0x0a, 0x09, 0x23, 0x15, 0x00, 0x25, 0x64,
    0x75, 0x08, 0x95, 0x01, 0x91, 0x02, 0x09, 0x21, 0x15, 0x01, 0x25, 0x04,
    0x91, 0x02, 0xc0,
];

#[test]
fn the_trigger_report_is_found_in_the_descriptor() {
    let report = AutoTriggerReport::parse(&DESCRIPTOR).unwrap();
    let field = |offset, size| Field { offset, size };
    assert_eq!(
        report,
        AutoTriggerReport {
            id: 9,
            bytes: 9,
            trigger: field(64, 8),
            waveforms: vec![(3, field(0, 16)), (4, field(16, 16))],
        }
    );
    // Release is number 3 here and press number 4.
    let mut data = [0x07, 0x10, 0x06, 0x10, 0, 0, 0, 0, 3];
    assert_eq!(report.native_trigger(&data), Some(3), "as the pad has it");
    report.trigger.set(&mut data, ORDINAL_STOP);
    assert_eq!(data, [0x07, 0x10, 0x06, 0x10, 0, 0, 0, 0, 2]);
    assert_eq!(report.native_trigger(&data), Some(4), "left off by a crash");
    data[2] = 0;
    assert_eq!(report.native_trigger(&data), None);
}

#[test]
fn descriptors_that_are_cut_or_damaged_do_no_harm() {
    for end in 0..DESCRIPTOR.len() {
        AutoTriggerReport::parse(&DESCRIPTOR[..end]);
    }
    for at in 0..DESCRIPTOR.len() {
        for value in [0, 0x7f, 0xff] {
            let mut damaged = DESCRIPTOR;
            damaged[at] = value;
            if let Some(report) = AutoTriggerReport::parse(&damaged) {
                report.native_trigger(&vec![0xff; report.bytes]);
            }
        }
    }
}

#[test]
fn values_may_cross_bytes() {
    let field = Field { offset: 6, size: 5 };
    let mut data = [0xff, 0xff];
    field.set(&mut data, 0b10010);
    assert_eq!(data, [0b1011_1111, 0b1111_1100]);
    assert_eq!(field.get(&data), 0b10010);
}
