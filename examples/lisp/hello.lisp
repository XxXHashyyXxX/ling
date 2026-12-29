; functions, lists of arguments, and loops written as calls
(define (fact n) (if (< n 2) 1 (* n (fact (- n 1)))))
(fact 10)
(define add (lambda (a b) (+ a b)))
(add 3 4)
(let ((x 3) (y 4)) (+ (* x x) (* y y)))
(define (count n) (if (= n 0) "done" (count (- n 1))))
(count 1000000)
