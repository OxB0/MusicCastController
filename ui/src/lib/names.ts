import type { Device } from './api';

const INPUTS: Record<string, string> = {
  airplay: 'AirPlay', mc_link: 'Linked room', server: 'Network stream', net_radio: 'Net radio', bluetooth: 'Bluetooth',
  usb: 'USB', tuner: 'Radio', tv: 'TV', main_sync: 'Same as main room', phono: 'Phono', spotify: 'Spotify',
};
export const inputName = (device: Device, id?: string) =>
  !id ? '' : device.input_names[id] && !/^[A-Z ]+$/.test(device.input_names[id]) ? device.input_names[id] : (INPUTS[id] ?? device.input_names[id] ?? id.toUpperCase());

const SERVICES = ['spotify', 'tidal', 'qobuz', 'deezer', 'amazon_music', 'napster', 'alexa', 'net_radio'];
export const isService = (id: string) => SERVICES.includes(id);

export const inputIcon = (id = '') =>
  id.startsWith('hdmi') || id === 'tv' ? 'tv' : id === 'tuner' || id === 'net_radio' ? 'radio' : id === 'bluetooth' ? 'bluetooth'
  : id === 'usb' ? 'usb' : id === 'airplay' || id === 'server' ? 'cast' : id === 'mc_link' || id === 'main_sync' ? 'link' : isService(id) ? 'note' : 'plug';

export const clock = (seconds = 0) => `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, '0')}`;
export const frequency = (band: string, value: number) => (band === 'fm' ? `${(value / 1000).toFixed(2)} MHz` : `${value} kHz`);
export const artwork = (device: Device, url?: string) => (!url ? '' : url.startsWith('http') ? url : `http://${device.address}${url}`);
