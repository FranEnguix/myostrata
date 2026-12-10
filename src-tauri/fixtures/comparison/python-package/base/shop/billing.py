from .models import Basket


def invoice_total(basket: Basket, discount: float) -> float:
    subtotal = basket.total()
    if discount > 0:
        subtotal = subtotal - subtotal * discount
    rounded = round(subtotal, 2)
    return rounded


def tax_rate() -> float:
    return 0.2
