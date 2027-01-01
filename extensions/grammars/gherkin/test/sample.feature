# language: en
# A comment before the feature.
@billing @smoke-test @JIRA-123
Feature: Checkout for 2 kinds of customer
  As a returning customer
  I want to pay with a saved card
  So that checkout is quick

  Background: a shop with stock
    Given a shop named "Corner Store"
    And the following products:
      | name   | price | note          |
      | Teapot | 12.50 | has a \| pipe |
      | Cup    | 3     |               |

  @fast
  Scenario: Paying with a saved card
    The description of a scenario
    may run over two lines.

    Given I am signed in as "ana@example.com"
    # A comment between steps.
    When I buy 2 cups
    And I pay with the card ending 4242
    Then my order total is 6.00
    But no receipt is posted
    * the stock of cups goes down by 2

  Scenario: The order API
    When I send the order:
      """json
      {
        "product": "Cup",
        "count": 2,
        "gift": false
      }
      """
    Then the service receives:
      ```application/json
      { "ok": true }
      ```
    And the note says:
      """
      Thank you, "Ana".

      # Not a comment
      """

  @outline
  Scenario Outline: Discount for <tier> customers
    Given a <tier> customer
    When they spend <amount>
    Then they save <discount>%

    @regular
    Examples: Everyday tiers
      | tier   | amount | discount |
      | silver | 100    | 5        |
      | gold   | 100    | 10       |

    Examples:
      | tier     | amount | discount |
      | platinum | 100    | 20       |

  Rule: Refunds need a receipt
    Receipts are kept for 90 days.

    Background:
      Given a paid order

    Example: With a receipt < 90 days old
      Given issue #12 is fixed
      When I return the order
      Then I am refunded

    @wip
    Example: Without one, as in bug #7 and #8
      Given the refunds:
        | order | reason |
        | A-1   | see #9 |
      # A comment after a table.
      Then * is not a step here
