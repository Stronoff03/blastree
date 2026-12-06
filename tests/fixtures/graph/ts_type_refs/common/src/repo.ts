import type { Order } from "./types";

export interface Repo<T> {
  get(id: string): T | undefined;
}

export class OrderRepo implements Repo<Order> {
  private items = new Map<string, Order>();

  get(id: string) {
    return this.items.get(id);
  }
}
