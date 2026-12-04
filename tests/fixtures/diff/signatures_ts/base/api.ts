export function search(query: string): Result[] {
  return index.find(query);
}

export function paginate(items: Result[], page: number): Result[] {
  return items.slice(page * 20, page * 20 + 20);
}

export function highlight(text: string, term: string): string {
  return text.split(term).join(`<b>${term}</b>`);
}
