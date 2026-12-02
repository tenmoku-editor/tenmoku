000100 IDENTIFICATION DIVISION.                                         PAYROLL1
000200 PROGRAM-ID. PAYROLL.                                             PAYROLL1
000300 AUTHOR. ACCOUNTS PAYABLE TEAM.
000400* Weekly payroll: gross pay, overtime and a tax band per employee.
000500 ENVIRONMENT DIVISION.
000600 CONFIGURATION SECTION.
000700 SOURCE-COMPUTER. IBM-370.
000800 OBJECT-COMPUTER. IBM-370.
000900 DATA DIVISION.                                                   PAYROLL1
001000 WORKING-STORAGE SECTION.
001100 01  WS-EMPLOYEE-TABLE.
001200     05  WS-EMPLOYEE OCCURS 3 TIMES INDEXED BY EMP-IX.
001300         10  WS-NAME             PIC X(20).
001400         10  WS-HOURS            PIC 9(3)V9.
001500         10  WS-RATE             PIC 9(4)V99.
001600 01  WS-GROSS                    PIC 9(6)V99 VALUE ZERO.          CHG0042
001700 01  WS-OVERTIME                 PIC 9(4)V99 VALUE 0.
001800 01  WS-TOTAL                    PIC S9(8)V99 COMP-3 VALUE 0.
001900 01  WS-COUNT                    PIC 9(4) COMP VALUE 1.
002000 01  WS-BAND                     PIC X.
002100     88  BAND-LOW                VALUE "L".
002200     88  BAND-MID                VALUE "M".
002300     88  BAND-HIGH               VALUE "H".
002400 01  WS-EOF                      PIC X VALUE "N".
002500     88  END-OF-TABLE            VALUE "Y".
002600 01  WS-EDITED                   PIC $$$,$$9.99.
002700 01  WS-TITLE                    PIC X(60) VALUE "WEEKLY PAYROLL  PAYROLL1
002800-    " REPORT FOR THE ACCOUNTS PAYABLE DEPARTMENT".
002900 COPY EMPREC.
003000* EMPREC.cpy holds a record like this one.
003100 01  WS-EMP-RECORD.
003200     05  EMP-ID                  PIC 9(6).                        EMPREC
003300     05  EMP-DEPT                PIC X(4).                        EMPREC
003400     05  EMP-SALARY              PIC 9(4)V99 COMP-3.              EMPREC
003500     05  EMP-STATUS              PIC X.                           EMPREC
003600         88  EMP-ACTIVE          VALUE "A".                       EMPREC
003700/ Procedure division starts on a new listing page.
003800 PROCEDURE DIVISION.                                              PAYROLL1
003900 MAIN-PARA.
004000     DISPLAY WS-TITLE
004100     MOVE "ADA LOVELACE" TO WS-NAME (1)
004200     MOVE 42.5 TO WS-HOURS (1)
004300     MOVE 0035.50 TO WS-RATE (1)
004400     PERFORM CALC-PARA VARYING EMP-IX FROM 1 BY 1 UNTIL EMP-IX > 3
004500     PERFORM UNTIL END-OF-TABLE                                   CHG0042
004600         ADD 1 TO WS-COUNT  *> one more pass
004700         IF WS-COUNT > 3
004800             MOVE "Y" TO WS-EOF
004900         END-IF
005000     END-PERFORM
005100     MOVE WS-TOTAL TO WS-EDITED
005200     DISPLAY "TOTAL PAID: " WS-EDITED
005300     STOP RUN.
005400* Gross pay for one employee, and its tax band.
005500 CALC-PARA.
005600     IF WS-HOURS (EMP-IX) > 40
005700         COMPUTE WS-OVERTIME =
005800* Hours past 40, at time and a half.
005900             (WS-HOURS (EMP-IX) - 40) * WS-RATE (EMP-IX) * 1.5
006000         COMPUTE WS-GROSS ROUNDED =
006100             40 * WS-RATE (EMP-IX) + WS-OVERTIME
006200     ELSE
006300         COMPUTE WS-GROSS = WS-HOURS (EMP-IX) * WS-RATE (EMP-IX)
006400     END-IF
006500     EVALUATE TRUE
006600         WHEN WS-GROSS < 500
006700             SET BAND-LOW TO TRUE
006800         WHEN WS-GROSS < 2000
006900             SET BAND-MID TO TRUE
007000         WHEN OTHER
007100             SET BAND-HIGH TO TRUE
007200     END-EVALUATE
007300     ADD WS-GROSS TO WS-TOTAL
007400     DISPLAY WS-NAME (EMP-IX) " BAND " WS-BAND.                   PAYROLL1
007500D    DISPLAY "GROSS " WS-GROSS " FOR " WS-NAME (EMP-IX).
007600 SUMMARY-PARA
007700* A paragraph name and its period may be on different lines.
007800     .
007900     IF WS-TOTAL IS GREATER
008000* So may the words of a relational operator.
008100         THAN 0
008200         DISPLAY "PAID " WS-EDITED
008300     END-IF.
