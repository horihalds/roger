import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { VoiceCredentials } from "../protocol.ts";

export type IdentityStatus = {
  exists: boolean;
  publicKey: string | null;
};

export type IdentityExport = {
  publicKey: string;
  privateKey: string;
};

export type AppSettings = {
  serverUrl: string | null;
  lastChannelId: string | null;
  inputDeviceId: string | null;
  outputDeviceId: string | null;
  perUserVolumes: Record<string, number>;
};

export type AudioDeviceInfo = {
  index: number;
  host: string;
  id: string;
  name: string;
  supportsInput: boolean;
  supportsOutput: boolean;
  isDefaultInput: boolean;
  isDefaultOutput: boolean;
  defaultInputRate: number | null;
  defaultInputChannels: number | null;
  defaultInputFormat: string | null;
  defaultOutputRate: number | null;
  defaultOutputChannels: number | null;
  defaultOutputFormat: string | null;
};

export type DeviceInUse = {
  id: string;
  name: string;
  host: string;
};

export type VoiceStartArgs = {
  host: string;
  port: number;
  sessionId: string;
  streamId: string;
  c2sKey: string;
  s2cKey: string;
  inputDeviceId: string | null;
  outputDeviceId: string | null;
};

export type VoiceStarted = {
  input: DeviceInUse;
  output: DeviceInUse;
};

export type VoiceEventPayload =
  | { type: "pathState"; established: boolean }
  | { type: "levels"; localLevel: number; localSpeaking: boolean; remoteSpeaking: string[] }
  | { type: "deviceChanged"; direction: "input" | "output"; device: DeviceInUse }
  | { type: "deviceRecovering"; direction: "input" | "output"; message: string }
  | { type: "stopped"; reason: string | null };

export function credentialToStartArgs(
  credentials: VoiceCredentials,
  settings: Pick<AppSettings, "inputDeviceId" | "outputDeviceId">,
): VoiceStartArgs {
  return {
    host: credentials.host,
    port: credentials.port,
    sessionId: credentials.sessionId,
    streamId: credentials.streamId,
    c2sKey: credentials.c2sKey,
    s2cKey: credentials.s2cKey,
    inputDeviceId: settings.inputDeviceId,
    outputDeviceId: settings.outputDeviceId,
  };
}

export const desktop = {
  identityStatus: () => invoke<IdentityStatus>("identity_status"),
  identityGenerate: () => invoke<IdentityStatus>("identity_generate"),
  identityImport: (privateKeyHex: string) =>
    invoke<IdentityStatus>("identity_import", { privateKeyHex }),
  identityExport: () => invoke<IdentityExport>("identity_export"),
  identitySign: (purpose: "login" | "register", challengeHex: string) =>
    invoke<string>("identity_sign", { purpose, challengeHex }),
  settingsLoad: () => invoke<AppSettings>("settings_load"),
  settingsSave: (settings: AppSettings) => invoke<AppSettings>("settings_save", { settings }),
  audioListDevices: () => invoke<AudioDeviceInfo[]>("audio_list_devices"),
  openExternalLink: (url: string) => invoke<void>("open_external_link", { url }),
  voiceStart: (args: VoiceStartArgs) => invoke<VoiceStarted>("voice_start", { args }),
  voiceStop: () => invoke<void>("voice_stop"),
  voiceSetMuted: (muted: boolean) => invoke<void>("voice_set_muted", { muted }),
  voiceSetDeafened: (deafened: boolean) => invoke<void>("voice_set_deafened", { deafened }),
  voiceSetUserVolume: (streamId: string, volume: number) =>
    invoke<void>("voice_set_user_volume", { streamId, volume }),
  voiceSetInputDevice: (deviceId: string) =>
    invoke<DeviceInUse>("voice_set_input_device", { deviceId }),
  voiceSetOutputDevice: (deviceId: string) =>
    invoke<DeviceInUse>("voice_set_output_device", { deviceId }),
  onVoiceEvent(handler: (event: VoiceEventPayload) => void): Promise<UnlistenFn> {
    return listen<VoiceEventPayload>("voice-event", (event) => handler(event.payload));
  },
};
