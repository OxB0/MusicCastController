import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type ZoneStatus = {
  power?: 'on' | 'standby'; volume?: number; max_volume?: number; mute?: boolean; input?: string;
  sound_program?: string; sleep?: number; actual_volume?: { value: number; mode?: string; unit?: string };
  [key: string]: any;
} | null;

export type Device = {
  id: string; address: string; name: string; model: string; version: string; online: boolean;
  zones: Record<string, ZoneStatus>;
  zone_names: Record<string, string>; input_names: Record<string, string>; program_names: Record<string, string>;
  features: any; play: any; tuner: any; link: any;
};
export type Speaker = { id: string; name: string; model: string; address: string; unsupported: string | null };
export type CastState = 'connecting' | 'starting' | 'streaming' | 'reconnecting' | 'stopped';
export type Cast = { id: string; name: string; state: CastState; message: string | null; zones: string[]; playing: string[] };
export type RoomRef = { device: string; zone: string };
export type RoutineRoom = RoomRef & { power: boolean; volume?: number; input?: string; computer_audio: boolean };
export type Routine = { id: string; name: string; rooms: RoutineRoom[] };
export type Settings = {
  appearance: 'system' | 'light' | 'dark'; method: 'low_delay' | 'steady'; latency_ms: number; source: string | null;
  silence_local: boolean; close_to_tray: boolean; volume_keys: boolean; volume_popup: boolean; mute_light: boolean; delays: Record<string, number>; volumes: Record<string, number>;
  scene_names: Record<string, string>; routines: Routine[];
};
/** A room (or speaker, when `zone` is empty) changed with the volume keys. */
export type Keyed = { id: string; zone: string; volume: number | null; mute: boolean };
export type Capture = { Ok: string } | { Err: string } | null;
export type Snapshot = {
  devices: Device[]; speakers: Speaker[]; casts: Cast[]; capture: Capture; settings: Settings;
  can_mute: boolean; can_capture: boolean; can_take_keys: boolean; desktop: boolean; version: string;
};
export type HubEvent =
  | { type: 'device'; device: Device }
  | { type: 'progress'; id: string; seconds: number }
  | { type: 'list_changed'; id: string; list: string };

export type Backend = {
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  on<T>(event: string, handler: (payload: T) => void): Promise<unknown>;
};

const inApp = '__TAURI_INTERNALS__' in window;

/** In a plain browser during development, a stand-in with sample rooms. */
export const backend: Backend =
  !inApp && import.meta.env.DEV
    ? (await import('./mock')).mock
    : { call: (command, args) => invoke(command, args), on: (event, handler) => listen<any>(event, (e) => handler(e.payload)) };
