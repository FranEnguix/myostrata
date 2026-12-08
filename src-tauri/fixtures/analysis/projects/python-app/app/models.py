from dataclasses import dataclass
from enum import Enum


class Role(Enum):
    ADMIN = 1
    MEMBER = 2


@dataclass
class User:
    name: str
    role: Role


class Admin(User):
    pass
