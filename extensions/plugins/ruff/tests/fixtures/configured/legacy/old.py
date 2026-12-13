# -*- coding: utf-8 -*-
from __future__ import print_function
import sys
VALUES = [ 1,2,3 ]
def show(values = VALUES):
    print("values: {}".format(", ".join(str(v) for v in values)), file = sys.stderr)
    mapping = dict([(v, v * 2) for v in values])
    return mapping
