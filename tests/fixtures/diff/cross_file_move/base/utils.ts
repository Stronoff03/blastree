export function formatDate(date: Date): string {
  return date.toISOString().slice(0, 10);
}

function slugify(title: string): string {
  return title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

export function articleUrl(title: string, date: Date): string {
  return `/blog/${formatDate(date)}/${slugify(title)}`;
}
