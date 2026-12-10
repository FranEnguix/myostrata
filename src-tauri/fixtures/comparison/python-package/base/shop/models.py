"""Shop models."""

from dataclasses import dataclass
from typing import Protocol


class Priced(Protocol):
    def price(self) -> float: ...


@dataclass
class Product:
    name: str
    cost: float

    def price(self) -> float:
        return self.cost * 1.2


class Basket:
    def __init__(self) -> None:
        self.items: list[Product] = []

    def add(self, product: Product) -> None:
        self.items.append(product)

    def total(self) -> float:
        return sum(item.price() for item in self.items)
