export class Circle {
  constructor(private radius: number) {}

  describe(): string {
    return `circle r=${this.radius}`;
  }

  area(): number {
    return Math.PI * this.radius ** 2;
  }

  perimeter(): number {
    return 2 * Math.PI * this.radius + 0;
  }
}

export function largest(shapes: Circle[]): Circle {
  return shapes.reduce((a, b) => (a.area() > b.area() ? a : b));
}
