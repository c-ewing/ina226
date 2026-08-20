# INA226
This crate is an embedded-hal driver library implementation for the Texas Instruments INA226, a 36V, 16-bit, ultra-precise I2C current, voltage, and power monitor with alert. It relies on the `embedded-hal` 1.0.0 blocking `I2c` trait being implemented in the board hal. See the [product page](https://www.ti.com/product/INA226) for the datasheet and other notes.

## AI USAGE:
This was created with the help of `Claude`. The opinionated changes from [`justinlatimer/ina226`](https://github.com/justinlatimer/ina226) are based on my use case in a personal project. Additionally I wanted to explore LLM assisted coding.

## Value reporting

The INA226 reports shunt voltage and bus voltage directly, but its Current and Power registers read back zero until a calibration value has been programmed to the device.

## Comparison with existing

[`justinlatimer/ina226`](https://github.com/justinlatimer/ina226) handles this by returning return `Option<f64>` from `current_amps`/`power_watts`. The `None` is returned if you forgot to call `callibrate` first. Instead of this pattern I employed the type system to force compile time checking instead. Not calibrating is a compile error, not a `None` at runtime. Additionally the f64 is excessive and none of the embedded hardware im developing for has hardware double precision support. Hardware single precision is far more common and more than sufficient for the conversion math needed in the crate.

A quick comparison table:

| | this crate | `justinlatimer/ina226` |
|---|---|---|
| Raw reads (shunt/bus voltage, `current_raw`, `power_raw`) | always available, any state | always available |
| `current_amps`/`power_watts` while uncalibrated | doesn't compile | `Ok(None)` |
| Calibration state | typestate (`Uncalibrated`/`Calibrated`) | `Option` field, checked at runtime |
| I/O model | blocking only | blocking by default, optional `async` feature |
| Float width | `f32` | `f64` |

| Type | Exposes |
|---|---|
| `Ina226<I2C, Uncalibrated>` | raw register access, configuration — the default state after `new` |
| `Ina226<I2C, Calibrated>` | everything above, plus `current_amps`, `power_watts` — reached via `calibrate` |

## Examples

### Raw register access (no calibration required)

```rust,ignore
use ina226::{Ina226, DEFAULT_ADDRESS};

let mut ina226 = Ina226::new(i2c, DEFAULT_ADDRESS);

let shunt_uv = ina226.shunt_voltage_microvolts().unwrap();
let bus_mv = ina226.bus_voltage_millivolts().unwrap();
```

### Calibrated current and power

```rust,ignore
use ina226::{Ina226, DEFAULT_ADDRESS};

let uncalibrated = Ina226::new(i2c, DEFAULT_ADDRESS);

// 2mOhm shunt, 15A max expected current.
let mut ina226 = match uncalibrated.calibrate(0.002, 15.0) {
    Ok(calibrated) => calibrated,
    Err((_uncalibrated, e)) => panic!("calibrate failed: {e:?}"),
};

let current_amps = ina226.current_amps().unwrap();
let power_watts = ina226.power_watts().unwrap();
```

## Issues and pull requests are welcome
