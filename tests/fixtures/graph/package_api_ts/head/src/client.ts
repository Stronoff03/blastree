export interface ClientOptions {
  timeout: number;
}

export function fetchJson(url: string, init: object) {
  return request(url, 3);
}

export function request(url: string, retries: number) {
  return url;
}
