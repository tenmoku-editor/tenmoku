a:
	echo 1
		echo 2
    echo 3


  
	echo 4
b: a
	@echo b
	-echo c
	@-echo d
c:
