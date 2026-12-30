import { useEffect, useRef, useState, type FormEvent } from "react";

import {
  type Channel,
  type ClientMessage,
  type InviteCreated,
  type Message,
  type MessageAckEvent,
  type ServerMessage,
  type User,
  type VoiceCredentials,
  type VoiceJoinedEvent,
  type VoiceStream,
} from "../protocol.ts";
import { api, errorMessage } from "../lib/api.ts";
import {
  RogerConnection,
  type ConnectionStatus,
} from "../lib/connection.ts";
import { linkifyText } from "../lib/linkify.ts";
import {
  compareMessageIds,
  generateClientId,
  mergeMessages,
  newestMessageId,
  oldestMessageId,
} from "../lib/messages.ts";
import {
  credentialToStartArgs,
  desktop,
  type AppSettings,
  type AudioDeviceInfo,
  type DeviceInUse,
  type VoiceEventPayload,
} from "../lib/tauri.ts";

type Props = {
  serverUrl: string;
  token: string;
  user: User;
  settings: AppSettings;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onLogout: () => void;
};

type PendingRequest = {
  resolve: (message: ServerMessage) => void;
  reject: (error: Error) => void;
  timer: number;
};

type FailedAttempt = { channelId: string; clientId: string; content: string };

function sortChannels(channels: Channel[]): Channel[] {
  return [...channels].sort((a, b) => compareMessageIds(a.id, b.id));
}

function formatTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString();
}

export function MainScreen({
  serverUrl,
  token,
  user,
  settings,
  onSaveSettings,
  onLogout,
}: Props) {
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus>("connecting");
  const [fatalError, setFatalError] = useState<string | null>(null);
  const [channels, setChannels] = useState<Channel[]>([]);
  const [activeChannelId, setActiveChannelId] = useState<string | null>(null);
  const [messagesByChannel, setMessagesByChannel] = useState<Record<string, Message[]>>({});
  const [loadingMessages, setLoadingMessages] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [hasMoreOlder, setHasMoreOlder] = useState(false);
  const [composer, setComposer] = useState("");
  const [sending, setSending] = useState(false);
  const [messageError, setMessageError] = useState<string | null>(null);
  const [notice, setNotice] = useState<{ kind: "info" | "error"; text: string } | null>(null);
  const [newChannelName, setNewChannelName] = useState("");
  const [showCreateChannel, setShowCreateChannel] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameValue, setRenameValue] = useState("");
  const [invite, setInvite] = useState<InviteCreated | null>(null);
  const [inviteBusy, setInviteBusy] = useState(false);
  const [exportedKey, setExportedKey] = useState<string | null>(null);
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [inputDevice, setInputDevice] = useState<DeviceInUse | null>(null);
  const [outputDevice, setOutputDevice] = useState<DeviceInUse | null>(null);
  const [deviceWarning, setDeviceWarning] = useState<string | null>(null);
  const [volumes, setVolumes] = useState<Record<string, number>>(() => ({
    ...settings.perUserVolumes,
  }));

  const [inVoice, setInVoice] = useState(false);
  const [voiceBusy, setVoiceBusy] = useState(false);
  const [voiceCredentials, setVoiceCredentials] = useState<VoiceCredentials | null>(null);
  const [voiceStreams, setVoiceStreams] = useState<VoiceStream[]>([]);
  const [muted, setMuted] = useState(false);
  const [deafened, setDeafened] = useState(false);
  const [localLevel, setLocalLevel] = useState(0);
  const [localSpeaking, setLocalSpeaking] = useState(false);
  const [remoteSpeaking, setRemoteSpeaking] = useState<Set<string>>(new Set());
  const [pathEstablished, setPathEstablished] = useState(false);

  const connectionRef = useRef<RogerConnection | null>(null);
  const onEventRef = useRef<(message: ServerMessage) => void>(() => undefined);
  const voiceEventRef = useRef<(event: VoiceEventPayload) => void>(() => undefined);
  const onFatalRef = useRef<(reason: string) => void>(() => undefined);
  const pendingRef = useRef(new Map<string, PendingRequest>());
  const requestCounterRef = useRef(0);
  const messagesRef = useRef<Record<string, Message[]>>({});
  const channelsRef = useRef<Channel[]>([]);
  const activeChannelIdRef = useRef<string | null>(null);
  const settingsRef = useRef(settings);
  const openSaveRef = useRef(onSaveSettings);
  const failedAttemptRef = useRef<FailedAttempt | null>(null);
  const engineRunningRef = useRef(false);
  const intentionalStopRef = useRef(false);
  const voiceCredentialsRef = useRef<VoiceCredentials | null>(null);
  const voiceStreamsRef = useRef<VoiceStream[]>([]);
  const mutedRef = useRef(muted);
  const deafenedRef = useRef(deafened);

  settingsRef.current = settings;
  openSaveRef.current = onSaveSettings;
  mutedRef.current = muted;
  deafenedRef.current = deafened;
  channelsRef.current = channels;
  activeChannelIdRef.current = activeChannelId;
  voiceCredentialsRef.current = voiceCredentials;
  voiceStreamsRef.current = voiceStreams;

  function nextRequestId(): string {
    requestCounterRef.current += 1;
    return `r${requestCounterRef.current}`;
  }

  function setMessagesState(
    updater: (previous: Record<string, Message[]>) => Record<string, Message[]>,
  ): void {
    setMessagesByChannel((previous) => {
      const next = updater(previous);
      messagesRef.current = next;
      return next;
    });
  }

  function updateVoiceStreams(updater: (previous: VoiceStream[]) => VoiceStream[]): void {
    setVoiceStreams((previous) => {
      const next = updater(previous);
      voiceStreamsRef.current = next;
      return next;
    });
  }

  function rejectPending(reason: string): void {
    for (const [, pending] of pendingRef.current) {
      window.clearTimeout(pending.timer);
      pending.reject(new Error(reason));
    }
    pendingRef.current.clear();
  }

  function fireAndForgetLeave(): void {
    const connection = connectionRef.current;
    if (connection !== null && connection.isConnected()) {
      connection.send({ type: "leave_voice", requestId: nextRequestId() });
    }
  }

  async function persistSettings(next: AppSettings): Promise<void> {
    settingsRef.current = next;
    try {
      await openSaveRef.current(next);
    } catch (err) {
      setNotice({ kind: "error", text: `Failed to save settings: ${errorMessage(err)}` });
    }
  }

  async function refreshDevices(): Promise<void> {
    try {
      const list = await desktop.audioListDevices();
      setDevices(list);
    } catch (err) {
      setNotice({ kind: "error", text: `Failed to list audio devices: ${errorMessage(err)}` });
    }
  }

  async function applyStreamVolume(stream: VoiceStream): Promise<void> {
    if (stream.userId === user.id) return;
    const volume = settingsRef.current.perUserVolumes[stream.userId];
    if (volume === undefined || !engineRunningRef.current) return;
    try {
      await desktop.voiceSetUserVolume(stream.streamId, volume);
    } catch {
      // Best effort; mixer defaults to 1.0.
    }
  }

  async function applyAllStreamVolumes(streams: VoiceStream[]): Promise<void> {
    for (const stream of streams) {
      await applyStreamVolume(stream);
    }
  }

  async function startEngine(
    credentials: VoiceCredentials,
    streams: VoiceStream[],
  ): Promise<void> {
    const started = await desktop.voiceStart(
      credentialToStartArgs(credentials, settingsRef.current),
    );
    engineRunningRef.current = true;
    intentionalStopRef.current = false;
    setInputDevice(started.input);
    setOutputDevice(started.output);
    setDeviceWarning(null);
    setVoiceCredentials(credentials);
    voiceCredentialsRef.current = credentials;
    setInVoice(true);
    setPathEstablished(false);
    setLocalLevel(0);
    setLocalSpeaking(false);
    setRemoteSpeaking(new Set());
    if (mutedRef.current) await desktop.voiceSetMuted(true).catch(() => undefined);
    if (deafenedRef.current) await desktop.voiceSetDeafened(true).catch(() => undefined);
    await applyAllStreamVolumes(streams);
    let nextSettings = settingsRef.current;
    let changed = false;
    if (nextSettings.inputDeviceId !== null && nextSettings.inputDeviceId !== started.input.id) {
      nextSettings = { ...nextSettings, inputDeviceId: started.input.id };
      changed = true;
    }
    if (nextSettings.outputDeviceId !== null && nextSettings.outputDeviceId !== started.output.id) {
      nextSettings = { ...nextSettings, outputDeviceId: started.output.id };
      changed = true;
    }
    if (changed) await persistSettings(nextSettings);
  }

  async function stopEngine(): Promise<void> {
    intentionalStopRef.current = true;
    setPathEstablished(false);
    setLocalLevel(0);
    setLocalSpeaking(false);
    setRemoteSpeaking(new Set());
    if (engineRunningRef.current) {
      engineRunningRef.current = false;
      await desktop.voiceStop().catch(() => undefined);
    }
  }

  function sendRequest<T extends ServerMessage>(
    message: ClientMessage,
    timeoutMs = 10_000,
  ): Promise<T> {
    const connection = connectionRef.current;
    if (connection === null || !connection.send(message)) {
      return Promise.reject(new Error("Not connected to the server"));
    }
    const requestId = (message as { requestId?: unknown }).requestId;
    if (typeof requestId !== "string") {
      return Promise.reject(new Error("Missing request id"));
    }
    return new Promise<T>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        pendingRef.current.delete(requestId);
        reject(new Error("Request timed out"));
      }, timeoutMs);
      pendingRef.current.set(requestId, {
        resolve: resolve as (value: ServerMessage) => void,
        reject,
        timer,
      });
    });
  }

  async function loadLatest(channelId: string): Promise<void> {
    setLoadingMessages(true);
    try {
      const response = await api.listMessages(serverUrl, token, channelId, { limit: 50 });
      setMessagesState((previous) => ({
        ...previous,
        [channelId]: mergeMessages([], response.messages),
      }));
      if (activeChannelIdRef.current === channelId) {
        setHasMoreOlder(response.messages.length === 50);
      }
    } catch (err) {
      setNotice({ kind: "error", text: `Failed to load messages: ${errorMessage(err)}` });
    } finally {
      if (activeChannelIdRef.current === channelId) setLoadingMessages(false);
    }
  }

  async function catchUpChannel(channelId: string): Promise<void> {
    let last = newestMessageId(messagesRef.current[channelId] ?? []);
    if (last === null) return;
    for (let page = 0; page < 100; page += 1) {
      try {
        const response = await api.listMessages(serverUrl, token, channelId, {
          after: last,
          limit: 100,
        });
        if (response.messages.length === 0) break;
        setMessagesState((previous) => ({
          ...previous,
          [channelId]: mergeMessages(previous[channelId] ?? [], response.messages),
        }));
        const next = newestMessageId(response.messages);
        if (next === null || next === last) break;
        last = next;
        if (response.messages.length < 100) break;
      } catch {
        break;
      }
    }
  }

  async function loadOlder(): Promise<void> {
    const channelId = activeChannelIdRef.current;
    if (channelId === null) return;
    const oldest = oldestMessageId(messagesRef.current[channelId] ?? []);
    if (oldest === null) return;
    setLoadingOlder(true);
    try {
      const response = await api.listMessages(serverUrl, token, channelId, {
        before: oldest,
        limit: 50,
      });
      setMessagesState((previous) => ({
        ...previous,
        [channelId]: mergeMessages(previous[channelId] ?? [], response.messages),
      }));
      setHasMoreOlder(response.messages.length === 50);
    } catch (err) {
      setNotice({ kind: "error", text: `Failed to load older messages: ${errorMessage(err)}` });
    } finally {
      setLoadingOlder(false);
    }
  }

  function selectChannel(channelId: string): void {
    setActiveChannelId(channelId);
    activeChannelIdRef.current = channelId;
    setRenaming(false);
    setMessageError(null);
    setHasMoreOlder(false);
    void persistSettings({ ...settingsRef.current, lastChannelId: channelId });
  }

  // Initial devices and voice event subscription.
  useEffect(() => {
    void refreshDevices();
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    let cancelled = false;
    desktop
      .onVoiceEvent((event) => voiceEventRef.current(event))
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch((err) => {
        setNotice({
          kind: "error",
          text: `Failed to listen for voice events: ${errorMessage(err)}`,
        });
      });
    return () => {
      cancelled = true;
      if (unlisten !== null) unlisten();
    };
  }, []);

  // Server connection lifecycle.
  useEffect(() => {
    rejectPending("Connection closed");
    const connection = new RogerConnection({
      serverUrl,
      token,
      onEvent: (message) => onEventRef.current(message),
      onStatus: (status) => {
        setConnectionStatus(status);
        if (status !== "connected") rejectPending("Connection lost");
      },
      onFatal: (reason) => onFatalRef.current(reason),
    });
    connectionRef.current = connection;
    connection.start();
    return () => {
      connection.close();
      if (connectionRef.current === connection) connectionRef.current = null;
      rejectPending("Connection closed");
    };
  }, [serverUrl, token]);

  // Load newest history when selecting a channel on a connected socket.
  useEffect(() => {
    if (connectionStatus !== "connected" || activeChannelId === null) return;
    if (messagesRef.current[activeChannelId] !== undefined) return;
    void loadLatest(activeChannelId);
  }, [connectionStatus, activeChannelId]);

  onFatalRef.current = (reason: string): void => {
    setFatalError(reason);
    setConnectionStatus("disconnected");
    rejectPending(reason);
    fireAndForgetLeave();
    void stopEngine();
    setInVoice(false);
    setVoiceCredentials(null);
    setVoiceStreams([]);
  };

  voiceEventRef.current = (event: VoiceEventPayload): void => {
    switch (event.type) {
      case "pathState":
        setPathEstablished(event.established);
        break;
      case "levels":
        setLocalLevel(event.localLevel);
        setLocalSpeaking(event.localSpeaking);
        setRemoteSpeaking(new Set(event.remoteSpeaking));
        break;
      case "deviceChanged": {
        const nextSettings = { ...settingsRef.current };
        if (event.direction === "input") {
          setInputDevice(event.device);
          nextSettings.inputDeviceId = event.device.id;
        } else {
          setOutputDevice(event.device);
          nextSettings.outputDeviceId = event.device.id;
        }
        setDeviceWarning(null);
        void persistSettings(nextSettings);
        break;
      }
      case "deviceRecovering":
        setDeviceWarning(
          `${event.direction} device problem (${event.message}); switching/recovering…`,
        );
        break;
      case "stopped": {
        engineRunningRef.current = false;
        setPathEstablished(false);
        setLocalLevel(0);
        setLocalSpeaking(false);
        setRemoteSpeaking(new Set());
        if (event.reason !== null) {
          intentionalStopRef.current = false;
          fireAndForgetLeave();
          setNotice({ kind: "error", text: `Voice ended: ${event.reason}` });
          setInVoice(false);
          setVoiceCredentials(null);
          setVoiceStreams([]);
        } else if (!intentionalStopRef.current) {
          setInVoice(false);
          setVoiceCredentials(null);
          setVoiceStreams([]);
        }
        break;
      }
    }
  };

  async function handleJoinVoice(): Promise<void> {
    if (voiceBusy || connectionStatus !== "connected") return;
    setVoiceBusy(true);
    setMessageError(null);
    let joinedCredentials: VoiceCredentials | null = null;
    try {
      const requestId = nextRequestId();
      const joined = await sendRequest<VoiceJoinedEvent>(
        { type: "join_voice", requestId },
        15_000,
      );
      if (joined.type !== "voice_joined") throw new Error("Unexpected voice response");
      joinedCredentials = joined.voice;
      updateVoiceStreams((previous) => {
        const map = new Map(previous.map((stream) => [stream.streamId, stream]));
        for (const stream of joined.streams) map.set(stream.streamId, stream);
        return [...map.values()];
      });
      await startEngine(joined.voice, joined.streams);
    } catch (err) {
      if (joinedCredentials !== null) fireAndForgetLeave();
      if (engineRunningRef.current) await stopEngine();
      setInVoice(false);
      setVoiceCredentials(null);
      setVoiceStreams([]);
      setNotice({ kind: "error", text: `Could not join voice: ${errorMessage(err)}` });
    } finally {
      setVoiceBusy(false);
    }
  }

  async function handleLeaveVoice(): Promise<void> {
    if (voiceBusy) return;
    setVoiceBusy(true);
    try {
      await stopEngine();
      setInVoice(false);
      setVoiceCredentials(null);
      setVoiceStreams([]);
      setDeviceWarning(null);
      if (connectionRef.current?.isConnected()) {
        try {
          const requestId = nextRequestId();
          await sendRequest({ type: "leave_voice", requestId }, 5_000);
        } catch (err) {
          setNotice({ kind: "info", text: `Leave request not confirmed: ${errorMessage(err)}` });
        }
      }
    } finally {
      setVoiceBusy(false);
    }
  }

  async function toggleMute(): Promise<void> {
    const next = !muted;
    try {
      await desktop.voiceSetMuted(next);
      setMuted(next);
    } catch (err) {
      setNotice({ kind: "error", text: errorMessage(err) });
    }
  }

  async function toggleDeafen(): Promise<void> {
    const next = !deafened;
    try {
      await desktop.voiceSetDeafened(next);
      setDeafened(next);
    } catch (err) {
      setNotice({ kind: "error", text: errorMessage(err) });
    }
  }

  async function changeInputDevice(deviceId: string): Promise<void> {
    const nextSettings = {
      ...settingsRef.current,
      inputDeviceId: deviceId.length === 0 ? null : deviceId,
    };
    await persistSettings(nextSettings);
    if (!inVoice) return;
    try {
      const used = await desktop.voiceSetInputDevice(deviceId.length === 0 ? "default" : deviceId);
      setInputDevice(used);
      await persistSettings({ ...settingsRef.current, inputDeviceId: used.id });
    } catch (err) {
      setNotice({ kind: "error", text: `Could not switch input device: ${errorMessage(err)}` });
    }
  }

  async function changeOutputDevice(deviceId: string): Promise<void> {
    const nextSettings = {
      ...settingsRef.current,
      outputDeviceId: deviceId.length === 0 ? null : deviceId,
    };
    await persistSettings(nextSettings);
    if (!inVoice) return;
    try {
      const used = await desktop.voiceSetOutputDevice(
        deviceId.length === 0 ? "default" : deviceId,
      );
      setOutputDevice(used);
      await persistSettings({ ...settingsRef.current, outputDeviceId: used.id });
    } catch (err) {
      setNotice({ kind: "error", text: `Could not switch output device: ${errorMessage(err)}` });
    }
  }

  function changeVolume(userId: string, streamId: string, value: number): void {
    setVolumes((previous) => ({ ...previous, [userId]: value }));
    if (engineRunningRef.current) {
      void desktop.voiceSetUserVolume(streamId, value).catch(() => undefined);
    }
  }

  async function persistVolumes(): Promise<void> {
    await persistSettings({ ...settingsRef.current, perUserVolumes: { ...volumes } });
  }

  async function submitMessage(event: FormEvent): Promise<void> {
    event.preventDefault();
    const channelId = activeChannelIdRef.current;
    if (channelId === null || sending) return;
    if (composer.trim().length === 0) return;
    const content = composer;
    let attempt = failedAttemptRef.current;
    if (attempt === null || attempt.channelId !== channelId || attempt.content !== content) {
      attempt = { channelId, clientId: generateClientId(), content };
      failedAttemptRef.current = attempt;
    }
    setSending(true);
    setMessageError(null);
    try {
      const requestId = nextRequestId();
      const ack = await sendRequest<MessageAckEvent>(
        {
          type: "send_message",
          requestId,
          channelId,
          clientId: attempt.clientId,
          content,
        },
        15_000,
      );
      if (ack.type !== "message_ack") throw new Error("Unexpected message response");
      setMessagesState((previous) => ({
        ...previous,
        [channelId]: mergeMessages(previous[channelId] ?? [], [ack.message]),
      }));
      setComposer("");
      failedAttemptRef.current = null;
    } catch (err) {
      setMessageError(errorMessage(err));
    } finally {
      setSending(false);
    }
  }

  async function deleteMessage(message: Message): Promise<void> {
    if (!window.confirm("Delete this message?")) return;
    setMessageError(null);
    try {
      await api.deleteMessage(serverUrl, token, message.id);
      setMessagesState((previous) => {
        const list = previous[message.channelId];
        if (list === undefined) return previous;
        return {
          ...previous,
          [message.channelId]: list.filter((item) => item.id !== message.id),
        };
      });
    } catch (err) {
      setMessageError(errorMessage(err));
    }
  }

  async function createChannel(event: FormEvent): Promise<void> {
    event.preventDefault();
    const name = newChannelName.trim();
    if (name.length === 0) return;
    try {
      const response = await api.createChannel(serverUrl, token, name);
      setChannels((previous) => {
        const next = sortChannels([
          ...previous.filter((channel) => channel.id !== response.channel.id),
          response.channel,
        ]);
        channelsRef.current = next;
        return next;
      });
      setNewChannelName("");
      setShowCreateChannel(false);
      selectChannel(response.channel.id);
    } catch (err) {
      setNotice({ kind: "error", text: `Could not create channel: ${errorMessage(err)}` });
    }
  }

  async function renameChannel(event: FormEvent): Promise<void> {
    event.preventDefault();
    const channelId = activeChannelIdRef.current;
    if (channelId === null) return;
    const name = renameValue.trim();
    if (name.length === 0) return;
    try {
      const response = await api.renameChannel(serverUrl, token, channelId, name);
      setChannels((previous) => {
        const next = previous.map((channel) =>
          channel.id === channelId ? response.channel : channel,
        );
        channelsRef.current = next;
        return next;
      });
      setRenaming(false);
    } catch (err) {
      setNotice({ kind: "error", text: `Could not rename channel: ${errorMessage(err)}` });
    }
  }

  async function deleteChannel(channelId: string): Promise<void> {
    if (!window.confirm("Delete this channel and all its messages?")) return;
    try {
      await api.deleteChannel(serverUrl, token, channelId);
      setChannels((previous) => {
        const next = previous.filter((channel) => channel.id !== channelId);
        channelsRef.current = next;
        return next;
      });
      setMessagesState((previous) => {
        const next = { ...previous };
        delete next[channelId];
        return next;
      });
      if (activeChannelIdRef.current === channelId) {
        const remaining = channelsRef.current[0] ?? null;
        setActiveChannelId(remaining?.id ?? null);
        activeChannelIdRef.current = remaining?.id ?? null;
      }
    } catch (err) {
      setNotice({ kind: "error", text: `Could not delete channel: ${errorMessage(err)}` });
    }
  }

  async function createInvite(): Promise<void> {
    setInviteBusy(true);
    try {
      const created = await api.createInvite(serverUrl, token);
      setInvite(created);
    } catch (err) {
      setNotice({ kind: "error", text: `Could not create invite: ${errorMessage(err)}` });
    } finally {
      setInviteBusy(false);
    }
  }

  async function exportIdentity(): Promise<void> {
    try {
      const exported = await desktop.identityExport();
      setExportedKey(exported.privateKey);
    } catch (err) {
      setNotice({ kind: "error", text: errorMessage(err) });
    }
  }

  async function logout(): Promise<void> {
    await stopEngine();
    fireAndForgetLeave();
    try {
      await api.logout(serverUrl, token);
    } catch {
      // Local logout proceeds even if the network is down.
    }
    connectionRef.current?.close();
    onLogout();
  }

  onEventRef.current = (message: ServerMessage): void => {
    const requestId = (message as { requestId?: unknown }).requestId;
    if (typeof requestId === "string" && pendingRef.current.has(requestId)) {
      const pending = pendingRef.current.get(requestId);
      if (pending !== undefined) {
        window.clearTimeout(pending.timer);
        pendingRef.current.delete(requestId);
        if (message.type === "error") {
          pending.reject(new Error(message.message));
          return;
        }
        pending.resolve(message);
      }
    }
    switch (message.type) {
      case "ready": {
        setFatalError(null);
        setChannels(message.channels);
        channelsRef.current = message.channels;
        const preferred =
          settingsRef.current.lastChannelId ?? activeChannelIdRef.current;
        let nextActive: string | null = null;
        if (
          preferred !== null &&
          message.channels.some((channel) => channel.id === preferred)
        ) {
          nextActive = preferred;
        } else if (
          activeChannelIdRef.current !== null &&
          message.channels.some((channel) => channel.id === activeChannelIdRef.current)
        ) {
          nextActive = activeChannelIdRef.current;
        } else {
          nextActive = message.channels[0]?.id ?? null;
        }
        setActiveChannelId(nextActive);
        activeChannelIdRef.current = nextActive;
        updateVoiceStreams(() => message.voice.streams);
        void (async () => {
          for (const channelId of Object.keys(messagesRef.current)) {
            if (message.channels.some((channel) => channel.id === channelId)) {
              await catchUpChannel(channelId);
            }
          }
          if (nextActive !== null && messagesRef.current[nextActive] !== undefined) {
            await catchUpChannel(nextActive);
          }
        })();
        const self = message.voice.self;
        if (self !== null) {
          if (
            engineRunningRef.current &&
            voiceCredentialsRef.current?.sessionId === self.sessionId
          ) {
            setVoiceCredentials(self);
            voiceCredentialsRef.current = self;
            void applyAllStreamVolumes(message.voice.streams);
          } else {
            void (async () => {
              if (engineRunningRef.current) await stopEngine();
              try {
                await startEngine(self, message.voice.streams);
              } catch (err) {
                fireAndForgetLeave();
                setInVoice(false);
                setVoiceCredentials(null);
                setVoiceStreams([]);
                setNotice({
                  kind: "error",
                  text: `Could not resume voice: ${errorMessage(err)}`,
                });
              }
            })();
          }
        } else if (engineRunningRef.current) {
          void stopEngine();
          setInVoice(false);
          setVoiceCredentials(null);
          setVoiceStreams([]);
        }
        break;
      }
      case "error": {
        if (typeof requestId === "string") return;
        setNotice({ kind: "error", text: message.message });
        break;
      }
      case "message_ack": {
        setMessagesState((previous) => {
          const list = previous[message.message.channelId];
          if (list === undefined) return previous;
          return {
            ...previous,
            [message.message.channelId]: mergeMessages(list, [message.message]),
          };
        });
        break;
      }
      case "message_created": {
        setMessagesState((previous) => {
          const channelId = message.message.channelId;
          const list = previous[channelId];
          if (list === undefined) return previous;
          return { ...previous, [channelId]: mergeMessages(list, [message.message]) };
        });
        break;
      }
      case "message_deleted": {
        setMessagesState((previous) => {
          const list = previous[message.channelId];
          if (list === undefined) return previous;
          return {
            ...previous,
            [message.channelId]: list.filter((item) => item.id !== message.messageId),
          };
        });
        break;
      }
      case "channel_created": {
        setChannels((previous) => {
          const next = sortChannels([
            ...previous.filter((channel) => channel.id !== message.channel.id),
            message.channel,
          ]);
          channelsRef.current = next;
          return next;
        });
        break;
      }
      case "channel_renamed": {
        setChannels((previous) => {
          const next = previous.map((channel) =>
            channel.id === message.channel.id ? message.channel : channel,
          );
          channelsRef.current = next;
          return next;
        });
        break;
      }
      case "channel_deleted": {
        setChannels((previous) => {
          const next = previous.filter((channel) => channel.id !== message.channelId);
          channelsRef.current = next;
          return next;
        });
        setMessagesState((previous) => {
          const next = { ...previous };
          delete next[message.channelId];
          return next;
        });
        if (activeChannelIdRef.current === message.channelId) {
          const remaining = channelsRef.current[0] ?? null;
          setActiveChannelId(remaining?.id ?? null);
          activeChannelIdRef.current = remaining?.id ?? null;
        }
        break;
      }
      case "voice_joined":
      case "voice_left":
      case "delete_ack":
        break;
      case "voice_stream_added": {
        updateVoiceStreams((previous) => [
          ...previous.filter((stream) => stream.streamId !== message.stream.streamId),
          message.stream,
        ]);
        void applyStreamVolume(message.stream);
        break;
      }
      case "voice_stream_removed": {
        updateVoiceStreams((previous) =>
          previous.filter((stream) => stream.streamId !== message.streamId),
        );
        setRemoteSpeaking((previous) => {
          const next = new Set(previous);
          next.delete(message.streamId);
          return next;
        });
        break;
      }
      case "voice_reset": {
        void stopEngine();
        setInVoice(false);
        setVoiceCredentials(null);
        setVoiceStreams([]);
        setRemoteSpeaking(new Set());
        setNotice({ kind: "info", text: "Voice session ended by the server." });
        break;
      }
      case "pong":
        break;
    }
  };

  const activeChannel = channels.find((channel) => channel.id === activeChannelId) ?? null;
  const activeMessages = activeChannelId === null ? [] : messagesByChannel[activeChannelId] ?? [];
  const selfStreamId = voiceCredentials?.streamId ?? null;
  const connected = connectionStatus === "connected";
  const audioIssue = deviceWarning ?? notice?.text ?? null;

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="server-header">
          <div>
            <strong>roger</strong>
            <div className="server-url" title={serverUrl}>{serverUrl}</div>
          </div>
          <span className={`status-dot status-${connectionStatus}`} title={connectionStatus} />
        </div>
        {connectionStatus !== "connected" ? (
          <div className="banner info compact">
            {fatalError ?? (connectionStatus === "reconnecting" ? "Reconnecting…" : "Connecting…")}
          </div>
        ) : null}

        {notice ? (
          <div className={`banner ${notice.kind} compact`}>
            <span>{notice.text}</span>
            <button type="button" className="link-button" onClick={() => setNotice(null)}>
              ×
            </button>
          </div>
        ) : null}
        {audioIssue && audioIssue !== notice?.text ? (
          <div className="banner info compact">{audioIssue}</div>
        ) : null}

        <section className="sidebar-section">
          <div className="section-title">
            <span>Text channels</span>
            {user.role === "admin" ? (
              <button
                type="button"
                className="small-button"
                onClick={() => setShowCreateChannel((value) => !value)}
              >
                +
              </button>
            ) : null}
          </div>
          {showCreateChannel && user.role === "admin" ? (
            <form className="inline-form" onSubmit={createChannel}>
              <input
                value={newChannelName}
                onChange={(event) => setNewChannelName(event.target.value)}
                placeholder="channel-name"
                maxLength={64}
              />
              <button type="submit" className="small-button">
                Add
              </button>
            </form>
          ) : null}
          <nav className="channel-list">
            {channels.map((channel) => (
              <button
                key={channel.id}
                type="button"
                className={channel.id === activeChannelId ? "channel active" : "channel"}
                onClick={() => selectChannel(channel.id)}
              >
                # {channel.name}
              </button>
            ))}
            {channels.length === 0 ? <p className="muted small">No channels yet.</p> : null}
          </nav>
        </section>

        <section className="sidebar-section voice-section">
          <div className="section-title">
            <span>Voice</span>
            {inVoice ? (
              <span className={pathEstablished ? "voice-state ok" : "voice-state"}>
                {pathEstablished ? "connected" : "connecting…"}
              </span>
            ) : null}
          </div>
          <div className="voice-controls">
            {inVoice ? (
              <>
                <div className="voice-buttons">
                  <button
                    type="button"
                    className={muted ? "voice-button active" : "voice-button"}
                    onClick={() => void toggleMute()}
                    disabled={voiceBusy}
                  >
                    {muted ? "Unmute" : "Mute"}
                  </button>
                  <button
                    type="button"
                    className={deafened ? "voice-button active" : "voice-button"}
                    onClick={() => void toggleDeafen()}
                    disabled={voiceBusy}
                  >
                    {deafened ? "Undeafen" : "Deafen"}
                  </button>
                </div>
                <div className="meter-row">
                  <span>{muted || deafened ? "Mic muted" : "Mic"}</span>
                  <progress value={localLevel} max={1} />
                </div>
                <button
                  type="button"
                  className="secondary-button"
                  onClick={() => void handleLeaveVoice()}
                  disabled={voiceBusy}
                >
                  {voiceBusy ? "Leaving…" : "Leave voice"}
                </button>
                <div className="device-row">
                  <label className="field compact">
                    <span>Input device</span>
                    <select
                      value={settings.inputDeviceId ?? ""}
                      onChange={(event) => void changeInputDevice(event.target.value)}
                      disabled={voiceBusy}
                    >
                      <option value="">Default</option>
                      {devices
                        .filter((device) => device.supportsInput)
                        .map((device) => (
                          <option key={`${device.host}:${device.id}`} value={device.id}>
                            {device.name}
                          </option>
                        ))}
                    </select>
                  </label>
                  <label className="field compact">
                    <span>Output device</span>
                    <select
                      value={settings.outputDeviceId ?? ""}
                      onChange={(event) => void changeOutputDevice(event.target.value)}
                      disabled={voiceBusy}
                    >
                      <option value="">Default</option>
                      {devices
                        .filter((device) => device.supportsOutput)
                        .map((device) => (
                          <option key={`${device.host}:${device.id}`} value={device.id}>
                            {device.name}
                          </option>
                        ))}
                    </select>
                  </label>
                </div>
                <p className="muted small">
                  In: {inputDevice?.name ?? "default"} · Out: {outputDevice?.name ?? "default"}
                </p>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className="primary-button"
                  onClick={() => void handleJoinVoice()}
                  disabled={!connected || voiceBusy}
                >
                  {voiceBusy ? "Joining…" : "Join voice"}
                </button>
                <div className="device-row">
                  <label className="field compact">
                    <span>Input device</span>
                    <select
                      value={settings.inputDeviceId ?? ""}
                      onChange={(event) => void changeInputDevice(event.target.value)}
                    >
                      <option value="">Default</option>
                      {devices
                        .filter((device) => device.supportsInput)
                        .map((device) => (
                          <option key={`${device.host}:${device.id}`} value={device.id}>
                            {device.name}
                          </option>
                        ))}
                    </select>
                  </label>
                  <label className="field compact">
                    <span>Output device</span>
                    <select
                      value={settings.outputDeviceId ?? ""}
                      onChange={(event) => void changeOutputDevice(event.target.value)}
                    >
                      <option value="">Default</option>
                      {devices
                        .filter((device) => device.supportsOutput)
                        .map((device) => (
                          <option key={`${device.host}:${device.id}`} value={device.id}>
                            {device.name}
                          </option>
                        ))}
                    </select>
                  </label>
                </div>
              </>
            )}
            <button type="button" className="link-button" onClick={() => void refreshDevices()}>
              Refresh devices
            </button>
          </div>

          {inVoice || voiceStreams.length > 0 ? (
            <div className="voice-participants">
              {voiceStreams.map((stream) => {
                const isSelf = stream.streamId === selfStreamId;
                const speaking = isSelf
                  ? localSpeaking && !muted && !deafened
                  : remoteSpeaking.has(stream.streamId);
                const volume = volumes[stream.userId] ?? 1;
                return (
                  <div key={stream.streamId} className="participant">
                    <div className="participant-name">
                      <span className={speaking ? "speaking-dot active" : "speaking-dot"} />
                      <span>
                        {stream.name}
                        {stream.userId === user.id ? " (you)" : ""}
                      </span>
                    </div>
                    {!isSelf ? (
                      <input
                        type="range"
                        min={0}
                        max={2}
                        step={0.05}
                        value={volume}
                        aria-label={`Volume for ${stream.name}`}
                        onChange={(event) =>
                          changeVolume(
                            stream.userId,
                            stream.streamId,
                            Number(event.target.value),
                          )
                        }
                        onPointerUp={() => void persistVolumes()}
                        onKeyUp={() => void persistVolumes()}
                        onBlur={() => void persistVolumes()}
                      />
                    ) : null}
                  </div>
                );
              })}
            </div>
          ) : null}
        </section>

        <footer className="account">
          <div>
            <strong>{user.name}</strong>
            <span className="role-badge">{user.role}</span>
          </div>
          <div className="account-actions">
            {user.role === "admin" ? (
              <button type="button" className="link-button" onClick={() => void createInvite()}>
                {inviteBusy ? "Creating…" : "Create invite"}
              </button>
            ) : null}
            <button type="button" className="link-button" onClick={() => void exportIdentity()}>
              Back up identity
            </button>
            <button type="button" className="link-button danger" onClick={() => void logout()}>
              Sign out
            </button>
          </div>
          {invite ? (
            <div className="invite-box">
              <span className="label">One-time invite ({formatTime(invite.expiresAt)} expiry)</span>
              <code className="key-text">{invite.token}</code>
              <button type="button" className="link-button" onClick={() => setInvite(null)}>
                Dismiss
              </button>
            </div>
          ) : null}
          {exportedKey ? (
            <div className="invite-box warning-box">
              <span className="label">Private key — store offline, never share</span>
              <textarea readOnly value={exportedKey} rows={3} spellCheck={false} />
              <button type="button" className="link-button" onClick={() => setExportedKey(null)}>
                Hide
              </button>
            </div>
          ) : null}
        </footer>
      </aside>

      <main className="chat">
        {activeChannel ? (
          <>
            <header className="chat-header">
              <div className="chat-title">
                {renaming ? (
                  <form className="inline-form" onSubmit={renameChannel}>
                    <input
                      value={renameValue}
                      onChange={(event) => setRenameValue(event.target.value)}
                      maxLength={64}
                      autoFocus
                    />
                    <button type="submit" className="small-button">
                      Save
                    </button>
                    <button
                      type="button"
                      className="small-button"
                      onClick={() => setRenaming(false)}
                    >
                      Cancel
                    </button>
                  </form>
                ) : (
                  <h2># {activeChannel.name}</h2>
                )}
              </div>
              {user.role === "admin" && !renaming ? (
                <div className="chat-actions">
                  <button
                    type="button"
                    className="small-button"
                    onClick={() => {
                      setRenameValue(activeChannel.name);
                      setRenaming(true);
                    }}
                  >
                    Rename
                  </button>
                  <button
                    type="button"
                    className="small-button danger"
                    onClick={() => void deleteChannel(activeChannel.id)}
                  >
                    Delete
                  </button>
                </div>
              ) : null}
            </header>

            <section className="messages">
              {hasMoreOlder ? (
                <button
                  type="button"
                  className="secondary-button load-older"
                  onClick={() => void loadOlder()}
                  disabled={loadingOlder}
                >
                  {loadingOlder ? "Loading…" : "Load older messages"}
                </button>
              ) : null}
              {loadingMessages ? <p className="muted">Loading messages…</p> : null}
              {activeMessages.length === 0 && !loadingMessages ? (
                <p className="muted">No messages yet.</p>
              ) : null}
              {activeMessages.map((message) => {
                const canDelete = message.author.id === user.id || user.role === "admin";
                const segments = linkifyText(message.content);
                return (
                  <article key={message.id} className="message">
                    <div className="message-meta">
                      <strong>{message.author.name}</strong>
                      <span className="timestamp">{formatTime(message.createdAt)}</span>
                      {canDelete ? (
                        <button
                          type="button"
                          className="link-button danger message-delete"
                          onClick={() => void deleteMessage(message)}
                        >
                          delete
                        </button>
                      ) : null}
                    </div>
                    <div className="message-content">
                      {segments.map((segment, index) =>
                        segment.type === "link" ? (
                          <a
                            key={`${message.id}-${index}`}
                            href={segment.href}
                            rel="noreferrer noopener"
                            onClick={(event) => {
                              event.preventDefault();
                              void desktop
                                .openExternalLink(segment.href)
                                .catch((err) =>
                                  setNotice({ kind: "error", text: errorMessage(err) }),
                                );
                            }}
                          >
                            {segment.text}
                          </a>
                        ) : (
                          <span key={`${message.id}-${index}`}>{segment.text}</span>
                        ),
                      )}
                    </div>
                  </article>
                );
              })}
            </section>

            <form className="composer" onSubmit={(event) => void submitMessage(event)}>
              {messageError ? <div className="banner error compact">{messageError}</div> : null}
              <div className="composer-row">
                <textarea
                  value={composer}
                  onChange={(event) => setComposer(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && !event.shiftKey) {
                      event.preventDefault();
                      event.currentTarget.form?.requestSubmit();
                    }
                  }}
                  placeholder={`Message #${activeChannel.name}`}
                  rows={2}
                  maxLength={4000}
                  disabled={!connected || sending}
                />
                <button
                  type="submit"
                  className="primary-button"
                  disabled={!connected || sending || composer.trim().length === 0}
                >
                  {sending ? "Sending…" : "Send"}
                </button>
              </div>
            </form>
          </>
        ) : (
          <div className="empty-chat">
            <h2>No channel selected</h2>
            <p className="muted">
              {user.role === "admin"
                ? "Create a text channel in the sidebar to start chatting."
                : "Ask an admin to create a text channel."}
            </p>
          </div>
        )}
        {fatalError ? (
          <div className="fatal-overlay">
            <div className="fatal-card">
              <h2>Disconnected</h2>
              <p>{fatalError}</p>
              <button type="button" className="primary-button" onClick={onLogout}>
                Return to sign in
              </button>
            </div>
          </div>
        ) : null}
      </main>
    </div>
  );
}

