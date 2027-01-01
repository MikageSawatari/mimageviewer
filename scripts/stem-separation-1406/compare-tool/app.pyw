import sys
from pathlib import Path

sys.dont_write_bytecode = True
here = Path(__file__).resolve().parent
sys.path[:0] = [str(here), str(here / "lib")]

if __name__ == "__main__":
    from window import main

    main()
