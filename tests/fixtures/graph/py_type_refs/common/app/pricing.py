from app.models import Order


def price_of(order: Order) -> float:
    return order.total


def discounted(order: "Order", rate: float) -> float:
    return order.total * (1 - rate)
