import os.path

import requests

from app import models
from ..models import Role, User
from .missing import Thing


class Store:
    def __init__(self) -> None:
        self.users: list[User] = []
        self.session = requests.Session()

    def promote(self, user: "User") -> models.Admin:
        print(os.path.basename("x"))
        return models.Admin(user.name, Role.ADMIN)

    def broken(self) -> Thing:
        return Undefined()
