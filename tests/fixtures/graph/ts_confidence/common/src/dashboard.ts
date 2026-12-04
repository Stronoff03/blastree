export function renderTotal(engine: { compute(v: number): number }): number {
  return engine.compute(5);
}