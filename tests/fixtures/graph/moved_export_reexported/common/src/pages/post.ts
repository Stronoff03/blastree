import { slugify } from "../utils";

export function postUrl(title: string): string {
  return `/posts/${slugify(title)}`;
}