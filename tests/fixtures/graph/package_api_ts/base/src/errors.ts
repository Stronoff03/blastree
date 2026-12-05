export class HttpError extends Error {}

export function isHttpError(error: unknown) {
  return error instanceof HttpError;
}
