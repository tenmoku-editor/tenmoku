import os, sys
from typing import List


def greet( name:str,
          greeting = 'Hello' ) :
    message = greeting+", "+name+"!"
    if name == None:
        return
    print( message )
    return message

class  Greeter :
    def __init__(self,names:List[str]= []):
        self.names=names
    def run(self):
        for n in self.names: greet(n)
        l = lambda x : x*2
        return {  'count' : len(self.names), "café": "naïve — 文字" }
