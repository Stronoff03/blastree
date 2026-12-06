// Type parameters that shadow the `Order` type: none of these is an edge.
export function first<Order>(items: Order[]): Order | undefined {
  return items[0];
}

export type Keys<T> = { [Order in keyof T]: T[Order] };

export type Unwrap<T> = T extends Promise<infer Order> ? Order : T;

export class Box<Order> {
  constructor(public value: Order) {}
}
