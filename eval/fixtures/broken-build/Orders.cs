public class OrderService
{
    public decimal Total(decimal price, int quantity)
    {
        return price * quantity;
    }

    public decimal Checkout(decimal price)
    {
        return Total(price, 1);
    }

    public void Broken(
}
