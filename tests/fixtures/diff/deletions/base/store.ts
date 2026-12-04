export function getItem(id: string): Item | undefined {
  return cache.get(id) ?? load(id);
}

export function legacyGet(id: string): Item | undefined {
  return getItem(id.trim());
}

export function clearAll(): void {
  cache.clear();
}

function load(id: string): Item | undefined {
  return db.read(id);
}

function unusedHelper(): number {
  return 42;
}

export function fetchItem(id: string): Item | undefined {
  return getItem(id);
}

function audit(id: string): void {
  log.write(id);
}

export function track(id: string): void {
  audit(id);
}
