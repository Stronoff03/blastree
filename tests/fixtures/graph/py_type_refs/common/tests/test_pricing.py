from app.models import Order
from app.pricing import price_of


def test_price():
    sample: Order = Order()
    assert price_of(sample) == 0
