import { slugify } from "../strings";

export function homeUrl(name: string): string {
  return "/" + slugify(name);
}