export function getItem(id: string): Item | undefined {
  return cache.get(id) ?? load(id);
}

function clearAll(): void {
  cache.clear();
}

function load(id: string): Item | undefined {
  return db.read(id);
}

export function retrieveItem(id: string): Item | undefined {
  return getItem(id);
}

export function track(id: string): void {
  audit(id);
}
