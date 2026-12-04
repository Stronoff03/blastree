from app.pricing import _legacy_rate


def legacy_report(amount):
    return amount * _legacy_rate()