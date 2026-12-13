import pytest
from shop import Cart

def test_add():
    c = Cart()
    c.add("pear")
    assert c.items == {"pear": 1}
    assert False, "never"
