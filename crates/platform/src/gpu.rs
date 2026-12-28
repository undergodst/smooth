
use nvml_wrapper::{
    enum_wrappers::device::{Clock, TemperatureSensor},
    Nvml,
};

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    pub name: String,
    pub temperature: Option<u32>,
    pub utilization: Option<u32>,
    pub memory_utilization: Option<u32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub power_watts: Option<f32>,
    pub core_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub fan_percent: Option<u32>,
}

pub struct GpuMonitor {
    nvml: Nvml,
}

impl GpuMonitor {
    /// Initializes NVML once.
    pub fn new() -> Option<Self> {
        Nvml::init()
            .ok()
            .map(|nvml| Self { nvml })
    }

    /// Reads GPU telemetry without modifying GPU settings.
    pub fn sample(&self) -> Option<Gpu> {
        let device = self.nvml.device_by_index(0).ok()?;

        let utilization = device.utilization_rates().ok();
        let memory = device.memory_info().ok();

        Some(Gpu {
            name: device
                .name()
                .unwrap_or_else(|_| "NVIDIA GPU".to_string()),

            temperature: device
                .temperature(TemperatureSensor::Gpu)
                .ok(),

            utilization: utilization.as_ref().map(|v| v.gpu),

            memory_utilization: utilization.as_ref().map(|v| v.memory),

            memory_used: memory.as_ref().map(|v| v.used),

            memory_total: memory.as_ref().map(|v| v.total),

            power_watts: device
                .power_usage()
                .ok()
                .map(|mw| mw as f32 / 1000.0),

            core_clock_mhz: device
                .clock_info(Clock::Graphics)
                .ok(),

            memory_clock_mhz: device
                .clock_info(Clock::Memory)
                .ok(),

            fan_percent: device.fan_speed(0).ok(),
        })
    }
}
