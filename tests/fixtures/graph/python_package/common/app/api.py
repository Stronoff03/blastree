from fastapi import FastAPI

from app import pricing

app = FastAPI()


class Checkout:
    def price(self, amount):
        return self.round(pricing.total(amount))

    def round(self, value):
        return round(value, 2)


@app.get("/total")
def get_total(amount: float):
    return Checkout().price(amount)