class Square {
  constructor(private side: number) {}

  area(): number {
    return this.side * this.side;
  }

  perimeter(): number {
    return 4 * this.side;
  }
}

export { Square };
