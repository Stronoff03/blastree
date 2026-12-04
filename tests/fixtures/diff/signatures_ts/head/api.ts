export function search(query: string, limit?: number): Result[] {
  return index.find(query);
}

export function paginate(items: Result[], page: number, pageSize: number): Result[] {
  return items.slice(page * 20, page * 20 + 20);
}

export function highlight(source: string, term: string): string {
  return source.split(term).join(`<b>${term}</b>`);
}
