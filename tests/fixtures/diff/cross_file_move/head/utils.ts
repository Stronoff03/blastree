import { slugify } from "./strings";

export function formatDate(date: Date): string {
  return date.toISOString().slice(0, 10);
}

export function articleUrl(title: string, date: Date): string {
  return `/blog/${formatDate(date)}/${slugify(title)}`;
}
