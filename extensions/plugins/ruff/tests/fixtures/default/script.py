#!/usr/bin/env python3
"""A script outside the package."""
import json
def main():
    data = json.loads( '{"a": 1}' )
    try:
        print(data["a"])
    except:
        pass
    unused = 42  # noqa: F841
    also_unused = 43
if __name__ == "__main__": main()
