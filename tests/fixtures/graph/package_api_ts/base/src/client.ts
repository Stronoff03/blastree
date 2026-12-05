export interface ClientOptions {
  timeout: number;
  retries: number;
}

export function fetchJson(url: string) {
  return request(url);
}

export function request(url: string) {
  return url;
}

export function legacyHelper(x: number) {
  return x * 2;
}
