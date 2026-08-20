//! Integration tests driving the full `Ina226` API against a mock I2C bus,
//! checked against the datasheet's Table 6-1 worked example (2mOhm shunt,
//! 10A load, 12V common-mode bus).
//!
//! `Mock` is `Arc<Mutex<_>>`-backed internally: each test clones it before
//! moving the original into the driver, then calls `.done()` on the clone
//! afterward to assert all expected transactions were consumed.

use embedded_hal_mock::eh1::i2c::{Mock, Transaction};
use ina226::{DEFAULT_ADDRESS, Error, Ina226};

#[test]
fn shunt_and_bus_voltage_match_datasheet_table_6_1() {
    let expectations = [
        // Step 2: Shunt Register (01h) = 1F40h = 8000 dec = 20mV.
        Transaction::write_read(DEFAULT_ADDRESS, vec![0x01], vec![0x1F, 0x40]),
        // Step 3: Bus Voltage Register (02h) = 2570h = 9584 dec = 11.98V.
        Transaction::write_read(DEFAULT_ADDRESS, vec![0x02], vec![0x25, 0x70]),
    ];
    let mock = Mock::new(&expectations);
    let mut mock_check = mock.clone();
    let mut ina226 = Ina226::new(mock, DEFAULT_ADDRESS);

    // No calibration required for these.
    assert!((ina226.shunt_voltage_microvolts().unwrap() - 20_000.0).abs() < 1e-2);
    assert!((ina226.bus_voltage_millivolts().unwrap() - 11_980.0).abs() < 1e-2);

    mock_check.done();
}

#[test]
fn calibrate_and_scaled_readings_match_datasheet_table_6_1() {
    let expectations = [
        // Step 4: Calibration Register (05h) = A00h = 2560.
        Transaction::write(DEFAULT_ADDRESS, vec![0x05, 0x0A, 0x00]),
        // Step 5: Current Register (04h) = 2710h = 10000 dec = 10A.
        Transaction::write_read(DEFAULT_ADDRESS, vec![0x04], vec![0x27, 0x10]),
        // Step 6: Power Register (03h) = 12B8h = 4792 dec = 119.8W.
        Transaction::write_read(DEFAULT_ADDRESS, vec![0x03], vec![0x12, 0xB8]),
    ];
    let mock = Mock::new(&expectations);
    let mut mock_check = mock.clone();
    let uncalibrated = Ina226::new(mock, DEFAULT_ADDRESS);

    // max_expected_current_amps is chosen so the minimum-resolution
    // Current_LSB (see compute_calibration) lands on the table's simplified
    // 1mA/bit, reproducing its exact register and decimal values.
    let mut ina226 = uncalibrated
        .calibrate(0.002, 32.768)
        .unwrap_or_else(|(_, e)| panic!("calibrate failed: {e}"));

    assert!((ina226.current_amps().unwrap() - 10.0).abs() < 1e-3);
    assert!((ina226.power_watts().unwrap() - 119.8).abs() < 1e-3);

    mock_check.done();
}

#[test]
fn calibrate_rejects_invalid_inputs_and_returns_driver_untouched() {
    let expectations = [Transaction::write_read(
        DEFAULT_ADDRESS,
        vec![0xFE],
        vec![0x54, 0x49],
    )];
    let mock = Mock::new(&expectations);
    let mut mock_check = mock.clone();
    let ina226 = Ina226::new(mock, DEFAULT_ADDRESS);

    let (mut uncalibrated, err) = match ina226.calibrate(0.0, 15.0) {
        Ok(_) => panic!("expected calibrate to reject a zero shunt resistance"),
        Err(pair) => pair,
    };
    assert!(matches!(err, Error::InvalidCalibration));

    // The rejected calibrate() call performed no I2C transaction at all, so
    // the driver handed back is still fully usable; this is the only
    // transaction in `expectations`.
    assert_eq!(uncalibrated.manufacturer_id().unwrap(), 0x5449);

    mock_check.done();
}

#[test]
fn recalibrate_updates_scaling_in_place() {
    let expectations = [
        // calibrate(0.002, 32.768): CAL = 2560 (0A00h), Current_LSB = 1mA/bit.
        Transaction::write(DEFAULT_ADDRESS, vec![0x05, 0x0A, 0x00]),
        // recalibrate(0.002, 65.536): CAL = 1280 (0500h), Current_LSB = 2mA/bit.
        Transaction::write(DEFAULT_ADDRESS, vec![0x05, 0x05, 0x00]),
        // Same raw Current Register content as the Table 6-1 example.
        Transaction::write_read(DEFAULT_ADDRESS, vec![0x04], vec![0x27, 0x10]),
    ];
    let mock = Mock::new(&expectations);
    let mut mock_check = mock.clone();
    let uncalibrated = Ina226::new(mock, DEFAULT_ADDRESS);

    let mut ina226 = uncalibrated
        .calibrate(0.002, 32.768)
        .unwrap_or_else(|(_, e)| panic!("calibrate failed: {e}"));

    ina226
        .recalibrate(0.002, 65.536)
        .expect("recalibrate failed");

    // Same raw register content, but recalibrate() doubled the Current_LSB,
    // so the scaled reading doubles too (10A -> 20A).
    assert!((ina226.current_amps().unwrap() - 20.0).abs() < 1e-3);

    mock_check.done();
}
