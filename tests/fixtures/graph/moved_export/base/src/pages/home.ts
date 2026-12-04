import { slugify } from "../utils";

export function homeUrl(name: string): string {
  return "/" + slugify(name);
}