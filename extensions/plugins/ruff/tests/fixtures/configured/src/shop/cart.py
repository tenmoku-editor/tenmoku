from typing import Dict, List, Optional
import os
import collections

class cart:
    """A cart.

    >>> c = cart( )
    >>> c.add( "apple",2 )
    """
    def __init__(self, items: Optional[Dict[str, int]] = None) -> None:
        self.items: Dict[str,int] = items or dict()
    def add(self, name: str, count: int = 1) -> None:
        if name in self.items.keys():
            self.items[name] = self.items[name] + count
        else:
            self.items[name] = count
    def names(self) -> List[str]:
        return list([n for n in self.items])
    def total(self, prices: Dict[str, float]) -> float:
        total = 0.0
        for name, count in self.items.items(): total += prices[name] * count
        return total
    def describe(self) -> str:
        return "Cart with %d items costing more than the line length allows, surely" % len(self.items)
Cart = cart
