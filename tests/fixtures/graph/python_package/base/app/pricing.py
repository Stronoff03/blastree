def _legacy_rate():
    return 0.1


def rate():
    return 0.18


def total(amount):
    return amount * (1 + rate())