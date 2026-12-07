from app import models


class Cart:
    orders: list[models.Order]
    owner: models.Customer


def empty_cart(owner: models.Customer) -> "Cart":
    return Cart()
