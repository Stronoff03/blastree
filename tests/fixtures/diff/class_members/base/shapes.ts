export class Circle {
  constructor(private radius: number) {}

  area(): number {
    return Math.PI * this.radius ** 2;
  }

  perimeter(): number {
    return 2 * Math.PI * this.radius;
  }

  describe(): string {
    return `circle r=${this.radius}`;
  }
}

class Square {
  constructor(private side: number) {}

  area(): number {
    return this.side * this.side;
  }

  perimeter(): number {
    return 4 * this.side;
  }
}

export function largest(shapes: Circle[]): Circle {
  return shapes.reduce((a, b) => (a.area() > b.area() ? a : b));
}
