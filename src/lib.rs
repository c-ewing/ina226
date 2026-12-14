#![doc = include_str!("../README.md")]
#![no_std]
#![deny(missing_docs)]

#[cfg(not(any(feature = "sync", feature = "async")))]
compile_error!("at least one of the `sync` or `async` features must be enabled");

#[cfg(feature = "sync")]
use embedded_hal::i2c::I2c as I2cSync;
#[cfg(feature = "async")]
use embedded_hal_async::i2c::I2c as I2cAsync;

/// Default I2C address of INA226 devices (A1 and A0 pins tied to GND).
///
/// See Table 6-2 of the datasheet for the other 15 addresses available by
/// strapping A0/A1 to GND, VS, SDA, or SCL.
pub const DEFAULT_ADDRESS: u8 = 0b100_0000;

const SHUNT_VOLTAGE_LSB_UV: f32 = 2.5;
const BUS_VOLTAGE_LSB_MV: f32 = 1.25;
/// Internal fixed value used to ensure calibration scaling is maintained
/// properly. Datasheet Equation 1.
const CAL_SCALING_VALUE: f32 = 0.005_12;
/// The Power Register LSB is internally programmed to equal 25 times the
/// programmed value of the Current_LSB. Datasheet Section 6.5.
const POWER_LSB_FACTOR: f32 = 25.0;
/// The Calibration Register's top bit is reserved; the usable field is 15 bits.
const CAL_MAX: u16 = 0x7FFF;

/// Register addresses. Datasheet Table 7-1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Register {
    Configuration = 0x00,
    ShuntVoltage = 0x01,
    BusVoltage = 0x02,
    Power = 0x03,
    Current = 0x04,
    Calibration = 0x05,
    MaskEnable = 0x06,
    AlertLimit = 0x07,
    ManufacturerId = 0xFE,
    DieId = 0xFF,
}

/// Number of samples collected and averaged per conversion. Datasheet Table 7-3.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Avg {
    /// 1 sample (power-on default).
    #[default]
    Samples1 = 0b000,
    /// 4 samples.
    Samples4 = 0b001,
    /// 16 samples.
    Samples16 = 0b010,
    /// 64 samples.
    Samples64 = 0b011,
    /// 128 samples.
    Samples128 = 0b100,
    /// 256 samples.
    Samples256 = 0b101,
    /// 512 samples.
    Samples512 = 0b110,
    /// 1024 samples.
    Samples1024 = 0b111,
}

impl From<u8> for Avg {
    fn from(value: u8) -> Self {
        match value & 0b111 {
            0b000 => Avg::Samples1,
            0b001 => Avg::Samples4,
            0b010 => Avg::Samples16,
            0b011 => Avg::Samples64,
            0b100 => Avg::Samples128,
            0b101 => Avg::Samples256,
            0b110 => Avg::Samples512,
            0b111 => Avg::Samples1024,
            _ => unreachable!("masked to 3 bits"),
        }
    }
}

/// Conversion time for a bus or shunt voltage measurement. Used for both the
/// VBUSCT and VSHCT fields of the Configuration Register, which share the
/// same set of timings. Datasheet Tables 7-4 and 7-5.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum ConversionTime {
    /// 140us.
    Us140 = 0b000,
    /// 204us.
    Us204 = 0b001,
    /// 332us.
    Us332 = 0b010,
    /// 588us.
    Us588 = 0b011,
    /// 1.1ms (power-on default).
    #[default]
    Us1100 = 0b100,
    /// 2.116ms.
    Us2116 = 0b101,
    /// 4.156ms.
    Us4156 = 0b110,
    /// 8.244ms.
    Us8244 = 0b111,
}

impl From<u8> for ConversionTime {
    fn from(value: u8) -> Self {
        match value & 0b111 {
            0b000 => ConversionTime::Us140,
            0b001 => ConversionTime::Us204,
            0b010 => ConversionTime::Us332,
            0b011 => ConversionTime::Us588,
            0b100 => ConversionTime::Us1100,
            0b101 => ConversionTime::Us2116,
            0b110 => ConversionTime::Us4156,
            0b111 => ConversionTime::Us8244,
            _ => unreachable!("masked to 3 bits"),
        }
    }
}

impl ConversionTime {
    /// The conversion time in microseconds. Datasheet Tables 7-4 and 7-5.
    pub const fn to_micros(self) -> u64 {
        match self {
            ConversionTime::Us140 => 140,
            ConversionTime::Us204 => 204,
            ConversionTime::Us332 => 332,
            ConversionTime::Us588 => 588,
            ConversionTime::Us1100 => 1100,
            ConversionTime::Us2116 => 2116,
            ConversionTime::Us4156 => 4156,
            ConversionTime::Us8244 => 8244,
        }
    }
}

/// Operating mode: continuous, triggered, or power-down. Datasheet Table 7-6.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Mode {
    /// Power-down (shutdown).
    PowerDown = 0b000,
    /// Single triggered shunt voltage conversion.
    ShuntVoltageTriggered = 0b001,
    /// Single triggered bus voltage conversion.
    BusVoltageTriggered = 0b010,
    /// Single triggered shunt and bus voltage conversion.
    ShuntBusVoltageTriggered = 0b011,
    /// Continuous shunt voltage conversion.
    ShuntVoltageContinuous = 0b101,
    /// Continuous bus voltage conversion.
    BusVoltageContinuous = 0b110,
    /// Continuous shunt and bus voltage conversion (power-on default).
    #[default]
    ShuntBusVoltageContinuous = 0b111,
}

impl From<u8> for Mode {
    fn from(value: u8) -> Self {
        match value & 0b111 {
            // The datasheet lists 0b000 and 0b100 as two separate rows that
            // both mean power-down; they collapse to one variant here.
            0b000 | 0b100 => Mode::PowerDown,
            0b001 => Mode::ShuntVoltageTriggered,
            0b010 => Mode::BusVoltageTriggered,
            0b011 => Mode::ShuntBusVoltageTriggered,
            0b101 => Mode::ShuntVoltageContinuous,
            0b110 => Mode::BusVoltageContinuous,
            0b111 => Mode::ShuntBusVoltageContinuous,
            _ => unreachable!("masked to 3 bits"),
        }
    }
}

/// The decoded state of the Configuration Register (00h). Datasheet Table 7-2.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Configuration {
    /// Averaging mode.
    pub avg: Avg,
    /// Bus voltage conversion time.
    pub bus_conversion_time: ConversionTime,
    /// Shunt voltage conversion time.
    pub shunt_conversion_time: ConversionTime,
    /// Operating mode.
    pub mode: Mode,
}

impl Configuration {
    fn to_register(self) -> u16 {
        // Bits 14:12 are reserved but are non-zero (0b100) in the
        // documented power-on-reset value; preserved here rather than
        // zeroed so a fresh `Configuration::default()` round-trips exactly.
        const RESERVED: u16 = 0b100 << 12;
        RESERVED
            | ((self.avg as u16) << 9)
            | ((self.bus_conversion_time as u16) << 6)
            | ((self.shunt_conversion_time as u16) << 3)
            | (self.mode as u16)
    }

    fn from_register(value: u16) -> Self {
        Self {
            avg: Avg::from((value >> 9) as u8),
            bus_conversion_time: ConversionTime::from((value >> 6) as u8),
            shunt_conversion_time: ConversionTime::from((value >> 3) as u8),
            mode: Mode::from(value as u8),
        }
    }
}

impl Default for Configuration {
    /// The documented power-on-reset value, `0x4127`.
    fn default() -> Self {
        Self::from_register(0x4127)
    }
}

bitflags::bitflags! {
    /// Alert configuration and status flags, Mask/Enable Register (06h).
    /// Datasheet Table 7-12.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct MaskEnableFlags: u16 {
        /// Assert Alert when shunt voltage exceeds the Alert Limit Register.
        const SHUNT_OVER_VOLTAGE = 1 << 15;
        /// Assert Alert when shunt voltage drops below the Alert Limit Register.
        const SHUNT_UNDER_VOLTAGE = 1 << 14;
        /// Assert Alert when bus voltage exceeds the Alert Limit Register.
        const BUS_OVER_VOLTAGE = 1 << 13;
        /// Assert Alert when bus voltage drops below the Alert Limit Register.
        const BUS_UNDER_VOLTAGE = 1 << 12;
        /// Assert Alert when calculated power exceeds the Alert Limit Register.
        const POWER_OVER_LIMIT = 1 << 11;
        /// Assert Alert when the Conversion Ready Flag is set.
        const CONVERSION_READY_ALERT = 1 << 10;
        /// Read-only: set when the enabled alert function is the source of an alert.
        const ALERT_FUNCTION_FLAG = 1 << 4;
        /// Read-only: set once all conversions/averaging/multiplication complete.
        const CONVERSION_READY_FLAG = 1 << 3;
        /// Read-only: set if an arithmetic operation overflowed.
        const MATH_OVERFLOW_FLAG = 1 << 2;
        /// Alert pin polarity: set for active-high, clear for active-low (default).
        const ALERT_POLARITY = 1 << 1;
        /// Alert latch enable: set for latched, clear for transparent (default).
        const ALERT_LATCH_ENABLE = 1 << 0;
    }
}

/// This crate's error type.
#[derive(Debug)]
pub enum Error<E> {
    /// An error on the underlying I2C bus.
    Interface(E),
    /// The given shunt resistance and max expected current do not produce a
    /// usable calibration register value (either input was non-positive, or
    /// the computed value over- or under-flows the register's 15-bit field).
    InvalidCalibration,
}

impl<E: core::fmt::Debug> core::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Interface(e) => write!(f, "interface error: {e:?}"),
            Self::InvalidCalibration => write!(
                f,
                "shunt resistance and max expected current do not produce a valid calibration register value"
            ),
        }
    }
}

impl<E: core::fmt::Debug + core::error::Error + 'static> core::error::Error for Error<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Interface(e) => Some(e),
            Self::InvalidCalibration => None,
        }
    }
}

mod sealed {
    pub trait CalibrationState {}
}

/// Typestate: the Calibration Register has not been programmed by this
/// driver. Raw register access and configuration are available; scaled
/// current and power readings are not, since the device itself reports
/// them as zero until calibrated (datasheet Section 6.5).
#[derive(Debug)]
pub struct Uncalibrated;
impl sealed::CalibrationState for Uncalibrated {}

/// Typestate: the Calibration Register holds a value consistent with the
/// stored `current_lsb`/`power_lsb`, produced by [`Ina226::calibrate`].
#[derive(Debug)]
pub struct Calibrated {
    current_lsb: f32,
    power_lsb: f32,
}
impl sealed::CalibrationState for Calibrated {}

/// An INA226 current/voltage/power monitor.
///
/// Raw register access (shunt/bus voltage, configuration, alert limits, IDs,
/// and the raw calibration register) is available regardless of the type
/// parameter. Real-valued current and power readings require the
/// [`Calibrated`] state, reached via [`Ina226::calibrate`].
#[maybe_async_cfg::maybe(idents(Ina226), sync(feature = "sync"), async(feature = "async"))]
pub struct Ina226<I2C, State: sealed::CalibrationState = Uncalibrated> {
    i2c: I2C,
    address: u8,
    state: State,
}

// Written by hand, not `#[derive(Debug)]`, so that `Ina226` stays `Debug`
// (and thus usable with `.expect()`/`.unwrap()` on `calibrate()`'s `Result`)
// even when `I2C` itself doesn't implement `Debug` — most concrete HAL I2C
// peripheral types don't. The bus itself isn't printed.
#[maybe_async_cfg::maybe(idents(Ina226), sync(feature = "sync"), async(feature = "async"))]
impl<I2C, State: sealed::CalibrationState + core::fmt::Debug> core::fmt::Debug
    for Ina226<I2C, State>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Ina226")
            .field("address", &self.address)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// Blocking [`Ina226`], built on `embedded-hal`'s blocking `I2c` trait.
#[cfg(feature = "sync")]
pub type Ina226<I2C, State = Uncalibrated> = Ina226Sync<I2C, State>;

/// Async [`Ina226`], built on `embedded-hal-async`'s `I2c` trait.
#[cfg(feature = "async")]
pub type AsyncIna226<I2C, State = Uncalibrated> = Ina226Async<I2C, State>;

#[maybe_async_cfg::maybe(idents(I2c, Ina226), sync(feature = "sync"), async(feature = "async"))]
impl<I2C: I2c> Ina226<I2C, Uncalibrated> {
    /// Create a new driver instance. The device's Calibration Register is
    /// `0x0000` at power-on, so a freshly constructed driver starts
    /// `Uncalibrated` to match.
    pub fn new(i2c: I2C, address: u8) -> Self {
        Self {
            i2c,
            address,
            state: Uncalibrated,
        }
    }

    /// Program the Calibration Register from a shunt resistance (ohms) and
    /// the maximum current (amps) expected through it, and transition to the
    /// [`Calibrated`] state, which exposes [`Ina226::current_amps`] and
    /// [`Ina226::power_watts`].
    ///
    /// On failure, returns the original `Uncalibrated` driver back alongside
    /// the error, rather than dropping the I2C peripheral.
    // A type alias would hide the (Self, Error) error-recovery shape from
    // the rendered signature, which is the point being documented above.
    #[allow(clippy::type_complexity)]
    pub async fn calibrate(
        mut self,
        shunt_resistance_ohms: f32,
        max_expected_current_amps: f32,
    ) -> Result<Ina226<I2C, Calibrated>, (Self, Error<I2C::Error>)> {
        let (register_value, current_lsb, power_lsb) =
            match compute_calibration(shunt_resistance_ohms, max_expected_current_amps) {
                Some(values) => values,
                None => return Err((self, Error::InvalidCalibration)),
            };

        if let Err(e) = self.write_u16(Register::Calibration, register_value).await {
            return Err((self, e));
        }

        Ok(Ina226 {
            i2c: self.i2c,
            address: self.address,
            state: Calibrated {
                current_lsb,
                power_lsb,
            },
        })
    }
}

#[maybe_async_cfg::maybe(idents(I2c, Ina226), sync(feature = "sync"), async(feature = "async"))]
impl<I2C: I2c> Ina226<I2C, Calibrated> {
    /// The calculated current flowing through the shunt resistor, in amps.
    pub async fn current_amps(&mut self) -> Result<f32, Error<I2C::Error>> {
        let raw = self.current_raw().await?;
        Ok(f32::from(raw) * self.state.current_lsb)
    }

    /// The calculated power being delivered to the load, in watts.
    pub async fn power_watts(&mut self) -> Result<f32, Error<I2C::Error>> {
        let raw = self.power_raw().await?;
        Ok(f32::from(raw) * self.state.power_lsb)
    }

    /// Re-run calibration with a new shunt resistance and/or max expected
    /// current, updating the Calibration Register and the scaling used by
    /// [`Ina226::current_amps`]/[`Ina226::power_watts`] in place.
    pub async fn recalibrate(
        &mut self,
        shunt_resistance_ohms: f32,
        max_expected_current_amps: f32,
    ) -> Result<(), Error<I2C::Error>> {
        let (register_value, current_lsb, power_lsb) =
            compute_calibration(shunt_resistance_ohms, max_expected_current_amps)
                .ok_or(Error::InvalidCalibration)?;
        self.write_u16(Register::Calibration, register_value)
            .await?;
        self.state.current_lsb = current_lsb;
        self.state.power_lsb = power_lsb;
        Ok(())
    }
}

/// Computes `(calibration_register_value, current_lsb, power_lsb)`, or
/// `None` if the inputs don't produce a value that fits the register's
/// 15-bit field. Shared by `calibrate` and `recalibrate`. Datasheet
/// Equations 1 and 2, Section 6.5.
fn compute_calibration(
    shunt_resistance_ohms: f32,
    max_expected_current_amps: f32,
) -> Option<(u16, f32, f32)> {
    if shunt_resistance_ohms <= 0.0 || max_expected_current_amps <= 0.0 {
        return None;
    }

    let current_lsb = max_expected_current_amps / 32768.0; // 2^15
    let power_lsb = current_lsb * POWER_LSB_FACTOR;
    // Round to nearest rather than truncate: f32 rounding error can land
    // just under a whole number (e.g. 2560 computes as 2559.9997) and a
    // truncating cast would silently produce a register value one LSB low.
    // `f32::round` needs `std`/`libm`; `+ 0.5` before truncating is
    // equivalent for this always-positive value (both inputs are already
    // checked `> 0.0` above) and doesn't need either.
    let register_value = (CAL_SCALING_VALUE / (current_lsb * shunt_resistance_ohms) + 0.5) as u16;

    if register_value == 0 || register_value > CAL_MAX {
        return None;
    }

    Some((register_value, current_lsb, power_lsb))
}

#[maybe_async_cfg::maybe(idents(I2c, Ina226), sync(feature = "sync"), async(feature = "async"))]
impl<I2C: I2c, S: sealed::CalibrationState> Ina226<I2C, S> {
    /// The raw Configuration Register value.
    pub async fn configuration_raw(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::Configuration).await
    }

    /// The decoded configuration.
    pub async fn configuration(&mut self) -> Result<Configuration, Error<I2C::Error>> {
        self.read_u16(Register::Configuration)
            .await
            .map(Configuration::from_register)
    }

    /// Set the device configuration.
    pub async fn set_configuration(
        &mut self,
        configuration: Configuration,
    ) -> Result<(), Error<I2C::Error>> {
        self.write_u16(Register::Configuration, configuration.to_register())
            .await
    }

    /// The raw shunt voltage measurement (LSB = 2.5uV, two's complement).
    pub async fn shunt_voltage_raw(&mut self) -> Result<i16, Error<I2C::Error>> {
        self.read_i16(Register::ShuntVoltage).await
    }

    /// The shunt voltage measurement, in microvolts. Always valid; does not
    /// require calibration.
    pub async fn shunt_voltage_microvolts(&mut self) -> Result<f32, Error<I2C::Error>> {
        Ok(f32::from(self.shunt_voltage_raw().await?) * SHUNT_VOLTAGE_LSB_UV)
    }

    /// The raw bus voltage measurement (LSB = 1.25mV, always non-negative).
    pub async fn bus_voltage_raw(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::BusVoltage).await
    }

    /// The bus voltage measurement, in millivolts. Always valid; does not
    /// require calibration.
    pub async fn bus_voltage_millivolts(&mut self) -> Result<f32, Error<I2C::Error>> {
        Ok(f32::from(self.bus_voltage_raw().await?) * BUS_VOLTAGE_LSB_MV)
    }

    /// The raw Power Register value. Reads back `0` until the device has
    /// been calibrated.
    pub async fn power_raw(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::Power).await
    }

    /// The raw Current Register value (two's complement). Reads back `0`
    /// until the device has been calibrated.
    pub async fn current_raw(&mut self) -> Result<i16, Error<I2C::Error>> {
        self.read_i16(Register::Current).await
    }

    /// The raw Calibration Register value.
    pub async fn calibration_raw(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::Calibration).await
    }

    /// Write the Calibration Register directly.
    ///
    /// This is a raw register write for advanced use and does not change
    /// the driver's typestate: it does not tell the driver what
    /// `current_lsb`/`power_lsb` correspond to the value written, so it
    /// cannot unlock [`Ina226::current_amps`]/[`Ina226::power_watts`]. Use
    /// [`Ina226::calibrate`] for that.
    pub async fn set_calibration_raw(&mut self, value: u16) -> Result<(), Error<I2C::Error>> {
        self.write_u16(Register::Calibration, value).await
    }

    /// The Mask/Enable Register: alert configuration and status flags.
    pub async fn mask_enable(&mut self) -> Result<MaskEnableFlags, Error<I2C::Error>> {
        self.read_u16(Register::MaskEnable)
            .await
            .map(MaskEnableFlags::from_bits_truncate)
    }

    /// Set the Mask/Enable Register.
    pub async fn set_mask_enable(
        &mut self,
        flags: MaskEnableFlags,
    ) -> Result<(), Error<I2C::Error>> {
        self.write_u16(Register::MaskEnable, flags.bits()).await
    }

    /// The Alert Limit Register: the threshold compared against the
    /// function selected in the Mask/Enable Register.
    pub async fn alert_limit(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::AlertLimit).await
    }

    /// Set the Alert Limit Register.
    pub async fn set_alert_limit(&mut self, value: u16) -> Result<(), Error<I2C::Error>> {
        self.write_u16(Register::AlertLimit, value).await
    }

    /// The unique manufacturer identification number. Fixed value `0x5449`.
    pub async fn manufacturer_id(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::ManufacturerId).await
    }

    /// The unique die identification and revision number.
    pub async fn die_id(&mut self) -> Result<u16, Error<I2C::Error>> {
        self.read_u16(Register::DieId).await
    }

    async fn read_u16(&mut self, register: Register) -> Result<u16, Error<I2C::Error>> {
        let mut buf = [0u8; 2];
        self.i2c
            .write_read(self.address, &[register as u8], &mut buf)
            .await
            .map_err(Error::Interface)?;
        Ok(u16::from_be_bytes(buf))
    }

    async fn read_i16(&mut self, register: Register) -> Result<i16, Error<I2C::Error>> {
        self.read_u16(register).await.map(|v| v as i16)
    }

    async fn write_u16(&mut self, register: Register, value: u16) -> Result<(), Error<I2C::Error>> {
        let bytes = value.to_be_bytes();
        self.i2c
            .write(self.address, &[register as u8, bytes[0], bytes[1]])
            .await
            .map_err(Error::Interface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_default_round_trips_por_value() {
        assert_eq!(Configuration::default().to_register(), 0x4127);
    }

    #[test]
    fn configuration_decodes_por_value() {
        let config = Configuration::from_register(0x4127);
        assert_eq!(config.avg, Avg::Samples1);
        assert_eq!(config.bus_conversion_time, ConversionTime::Us1100);
        assert_eq!(config.shunt_conversion_time, ConversionTime::Us1100);
        assert_eq!(config.mode, Mode::ShuntBusVoltageContinuous);
    }

    #[test]
    fn conversion_time_to_micros_matches_datasheet_tables() {
        assert_eq!(ConversionTime::Us140.to_micros(), 140);
        assert_eq!(ConversionTime::Us204.to_micros(), 204);
        assert_eq!(ConversionTime::Us332.to_micros(), 332);
        assert_eq!(ConversionTime::Us588.to_micros(), 588);
        assert_eq!(ConversionTime::Us1100.to_micros(), 1100);
        assert_eq!(ConversionTime::Us2116.to_micros(), 2116);
        assert_eq!(ConversionTime::Us4156.to_micros(), 4156);
        assert_eq!(ConversionTime::Us8244.to_micros(), 8244);

        // const fn usable in const context
        const _: u64 = ConversionTime::Us8244.to_micros();
    }

    #[test]
    fn compute_calibration_min_current_lsb_matches_datasheet_equation_2() {
        // Datasheet Section 6.5.1: Current_LSB = 15A / 2^15 = 457.7uA/bit.
        let (_, current_lsb, _) = compute_calibration(0.002, 15.0).unwrap();
        assert!((current_lsb - 0.000_457_763_67).abs() < 1e-9);
    }

    #[test]
    fn compute_calibration_matches_datasheet_table_6_1() {
        // Table 6-1 picks a rounded Current_LSB of 1mA/bit rather than the
        // minimum-resolution 457.7uA/bit from Equation 2, "to simplify the
        // conversion process" (Section 6.5.1). This crate always computes
        // the minimum-resolution LSB (max_expected_current / 2^15), so to
        // reproduce the table's numbers (2mOhm shunt, 1mA/bit LSB, CAL =
        // 2560 = 0xA00) here, pick max_expected_current_amps such that
        // 15/32768 rounds up: 32.768A / 2^15 = exactly 1mA/bit.
        let (register_value, current_lsb, power_lsb) = compute_calibration(0.002, 32.768).unwrap();
        assert_eq!(register_value, 2560);
        assert!((current_lsb - 0.001).abs() < 1e-9);
        assert!((power_lsb - 0.025).abs() < 1e-9);
    }

    #[test]
    fn compute_calibration_rejects_non_positive_inputs() {
        assert!(compute_calibration(0.0, 15.0).is_none());
        assert!(compute_calibration(0.002, 0.0).is_none());
        assert!(compute_calibration(-0.002, 15.0).is_none());
    }

    #[test]
    fn compute_calibration_rejects_out_of_range_register_value() {
        // An enormous shunt resistance drives the computed register value to 0.
        assert!(compute_calibration(1_000_000.0, 15.0).is_none());
    }
}
