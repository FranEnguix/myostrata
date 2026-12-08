"""Shapes and their registry.

Used by the drawing service.
"""

from __future__ import annotations

import os.path as osp, sys
from abc import ABC, abstractmethod
from dataclasses import dataclass, field
from enum import Enum
from typing import ClassVar, Generic, NewType, Protocol, TypeAlias, TypeVar, overload

from . import registry
from ..core.units import Meters as M, Scale
from .colors import *

__all__ = ["Shape", "Circle", "make"]

T = TypeVar("T")
ShapeId = NewType("ShapeId", int)
Points: TypeAlias = list["Point"]
MAX_SIDES = 12
_cache: dict[str, Shape] = {}
type Pair[K] = tuple[K, K]


class Color(Enum):
    """Fill colors."""

    RED = 1
    GREEN = 2
    _ignore_ = ["helper"]


class Drawable(Protocol):
    def draw(self, canvas: Canvas) -> None: ...


@dataclass(frozen=True)
class Point:
    x: float
    y: float = 0.0
    origin: ClassVar[Point]


class Shape(ABC, Generic[T]):
    """A drawable shape."""

    sides = 0

    def __init__(self, name: str, scale: Scale) -> None:
        self.name = name
        self._scale: Scale = scale
        self.__secret = registry.lookup(name)

    @property
    def label(self) -> str:
        """The display label."""
        return self.name

    @label.setter
    def label(self, value: str) -> None:
        self.name = value

    @abstractmethod
    def area(self) -> float: ...

    @classmethod
    def unit(cls) -> Shape:
        return cls("unit", Scale())

    @staticmethod
    async def load(path: "osp.PathLike") -> "Shape[T]":
        data = sys.stdin.read()
        return make(data)

    class Meta:
        ordering = "name"


class Circle(Shape[float], metaclass=Registered):
    def area(self) -> float:
        helper = compute
        return helper(self.radius) * M(1).value

    def __repr__(self):
        return f"Circle({self.radius})"

    def set_radius(self, radius):
        self.radius = radius


@overload
def make(data: str) -> Shape: ...
@overload
def make(data: bytes) -> Shape: ...
def make(data):
    shape = Circle("c", Scale())
    return shape


if sys.platform == "win32":
    def platform() -> str:
        return "windows"
else:
    def platform() -> str:
        return "posix"

try:
    import ujson as json
except ImportError:
    import json
