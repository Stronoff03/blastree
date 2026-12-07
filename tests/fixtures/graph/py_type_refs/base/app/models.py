class Order:
    id: str
    total: float
    coupon: str | None = None


class OrderId(str):
    pass


class Customer:
    name: str
