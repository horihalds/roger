use serde::Serialize;

use voice_engine::device::{DeviceInfo, list_devices};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub index: usize,
    pub host: String,
    pub id: String,
    pub name: String,
    pub supports_input: bool,
    pub supports_output: bool,
    pub is_default_input: bool,
    pub is_default_output: bool,
    pub default_input_rate: Option<u32>,
    pub default_input_channels: Option<u16>,
    pub default_input_format: Option<String>,
    pub default_output_rate: Option<u32>,
    pub default_output_channels: Option<u16>,
    pub default_output_format: Option<String>,
}

impl From<DeviceInfo> for AudioDeviceInfo {
    fn from(info: DeviceInfo) -> Self {
        Self {
            index: info.index,
            host: info.host,
            id: info.id,
            name: info.name,
            supports_input: info.supports_input,
            supports_output: info.supports_output,
            is_default_input: info.is_default_input,
            is_default_output: info.is_default_output,
            default_input_rate: info.default_input_rate,
            default_input_channels: info.default_input_channels,
            default_input_format: info.default_input_format,
            default_output_rate: info.default_output_rate,
            default_output_channels: info.default_output_channels,
            default_output_format: info.default_output_format,
        }
    }
}

pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    list_devices()
        .map(|devices| devices.into_iter().map(AudioDeviceInfo::from).collect())
        .map_err(|err| err.to_string())
}
