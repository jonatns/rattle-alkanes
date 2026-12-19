; Exact-input constant product swap. Mathematical integers throughout.
; A theorem passes if the solver finds no input violating it (unsat).
; Each query starts from the input domain alone. No previously proved
; property is assumed. Definitions do not restrict the inputs.
(set-logic QF_NIA)
(set-option :timeout 30000)
(declare-const x Int)
(declare-const y Int)
(declare-const dx Int)
(assert (and (> x 0) (> y 0) (> dx 0)))

; 3/1000 fee retained in the pool. Only the final division rounds.
(define-fun effective () Int (* dx 997))
(define-fun denominator () Int (+ (* x 1000) effective))
(define-fun numerator () Int (* effective y))
(define-fun q () Int (div numerator denominator))
(define-fun remainder () Int (- numerator (* q denominator)))
(define-fun new-x () Int (+ x dx))
(define-fun new-y () Int (- y q))
(define-fun k-before () Int (* x y))
(define-fun k-after () Int (* new-x new-y))
(define-fun fee-safe ((payout Int)) Bool
  (>= (* denominator (- y payout)) (* 1000 k-before)))

(echo "1. Positive denominator and numerator strictly below denominator times y")
(push 1)
(assert (not (and (> denominator 0) (> numerator 0)
                  (< numerator (* denominator y)))))
(check-sat)
(pop 1)

(echo "2. Floor division, remainder range and dust threshold")
(push 1)
(assert (not (and (>= q 0) (>= remainder 0) (< remainder denominator)
                  (= (> q 0) (>= numerator denominator)))))
(check-sat)
(pop 1)

(echo "3. The output reserve stays positive and cannot increase")
(push 1)
(assert (not (and (> new-y 0) (<= new-y y))))
(check-sat)
(pop 1)

(echo "4. Fee-adjusted product inequality with exact rounding slack")
(push 1)
(assert (not (and (fee-safe q)
                  (= (- (* denominator new-y) (* 1000 k-before)) remainder))))
(check-sat)
(pop 1)

; An arbitrary payout t is another free integer. This query rules out
; every counterexample to the equivalence, including payouts above y.
(declare-const t Int)
(echo "5. q is exactly the largest integer payout satisfying the fee inequality")
(push 1)
(assert (not (= (fee-safe t) (<= t q))))
(check-sat)
(pop 1)

(echo "6. The actual reserve product strictly increases when the pool keeps the fee")
(push 1)
(assert (not (and (> k-after k-before)
                  (= (* 1000 (- k-after k-before))
                     (+ remainder (* 3 dx new-y))))))
(check-sat)
(pop 1)

; Only this section imposes the implementation's upper bounds.
(assert (and (<= new-x 100000000) (<= y 100000000)))
(define-fun fits-u64 ((z Int)) Bool (and (<= 0 z) (<= z 18446744073709551615)))

(echo "7. All quote intermediates and reserve updates fit unsigned 64-bit values")
(push 1)
(assert (not (and
  (fits-u64 x) (fits-u64 dx) (fits-u64 y)
  (fits-u64 (* 1000 x)) (fits-u64 effective)
  (fits-u64 denominator) (<= denominator 100000000000)
  (fits-u64 numerator) (<= numerator 9970000000000000000)
  (fits-u64 q) (fits-u64 new-x) (fits-u64 new-y))))
(check-sat)
(pop 1)

(echo "8. Reserve products and scaled terms for checking the inequalities fit u64")
(push 1)
(assert (not (and
  (fits-u64 k-before) (fits-u64 k-after)
  (fits-u64 (* 1000 k-before)) (fits-u64 (* 1000 k-after))
  (fits-u64 (* denominator new-y)) (fits-u64 (* denominator y))
  (fits-u64 (* q denominator)) (fits-u64 (* (+ q 1) denominator))
  (fits-u64 remainder) (fits-u64 (* 3 dx new-y))
  (fits-u64 (+ remainder (* 3 dx new-y))))))
(check-sat)
(pop 1)

; Positive control for the domain, negative control for the rule. Here
; ceiling is floor + 1 because the division is not exact. A wrong quote
; violates both the fee-adjusted and the unadjusted inequalities.
(echo "9. Rounding up can reduce the reserve product (expect sat)")
(push 1)
(assert (and (= x 1000) (= y 1000) (= dx 10)))
(define-fun rounded-up () Int (div (+ numerator (- denominator 1)) denominator))
(define-fun bad-product () Int (* new-x (- y rounded-up)))
(assert (and (> q 0) (fee-safe q) (> k-after k-before)
             (= rounded-up (+ q 1)) (< rounded-up y)
             (not (fee-safe rounded-up)) (< bad-product k-before)))
(check-sat)
(get-value (x y dx q rounded-up k-before k-after bad-product))
(pop 1)
(exit)
